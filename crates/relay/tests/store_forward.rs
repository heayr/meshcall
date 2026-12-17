//! E2E store-and-forward: сообщения оффлайн-пиру не теряются — relay ставит
//! Chat/Delete на очередь и доставляет их при следующем Register. Ring/звонки
//! НЕ копируются (старый ринг через часы — лишь шум).
//!
//! Тест спавнит реальный бинарь `meshcall-relay` на свободном localhost-порту
//! и два клиента проходят полный nonce-challenge, как боевые клиенты.

use futures_util::{SinkExt, StreamExt};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{ChatTag, Message as Wire, PeerId, decode, encode};
use mc_relay::{RelayCtl, RelayEvent, decode_event, register_frame};
use std::net::{SocketAddr, TcpListener};
use std::process::{Child, Stdio};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{WebSocketStream, connect_async, tungstenite::Message};

type Ws = WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

/// Тестовый секрет основателя и root-ключ (seed, hex) для локального relay.
/// Seed ≠ боевому FOUNDER_ROOT_PUB — подпись проверяем вручную через dalek.
const TEST_FOUNDER_SECRET: &str = "test-founder-secret";
const TEST_ROOT_SEED_HEX: &str =
    "1111111111111111111111111111111111111111111111111111111111111111";

/// Поднять бинарь relay на свободном localhost-порту; убивается при Drop.
/// `MC_RELAY_REMOTE=<ws-url>` — работать против внешнего relay (боевой VPS),
/// без локального спавна.
struct RelayProc {
    child: Option<Child>,
    url: String,
}

impl RelayProc {
    fn start() -> Self {
        if let Ok(url) = std::env::var("MC_RELAY_REMOTE") {
            return RelayProc {
                child: None,
                url,
            };
        }
        Self::spawn_local(&[])
    }

    /// Локальный relay С включённой founder-auth (тестовый secret + root seed).
    fn start_founder() -> Self {
        Self::spawn_local(&[
            ("MC_FOUNDER_SECRET", TEST_FOUNDER_SECRET),
            ("MC_FOUNDER_ROOT_KEY", TEST_ROOT_SEED_HEX),
        ])
    }

    /// Локальный relay С founder-auth и персистентным реестром верификации
    /// (`MC_VERIFICATION_FILE`) — уровни переживают перезапуск relay.
    fn start_founder_with_verification_file(path: &std::path::Path) -> Self {
        Self::spawn_local(&[
            ("MC_FOUNDER_SECRET", TEST_FOUNDER_SECRET),
            ("MC_FOUNDER_ROOT_KEY", TEST_ROOT_SEED_HEX),
            ("MC_VERIFICATION_FILE", path.to_str().expect("utf-8 path")),
        ])
    }

    /// Локальный relay БЕЗ env: founder-auth fail-closed (отказ всем).
    fn start_no_founder_env() -> Self {
        Self::spawn_local(&[])
    }

    fn spawn_local(envs: &[(&str, &str)]) -> Self {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
            l.local_addr().expect("local_addr").port()
        };
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_meshcall-relay"));
        cmd.arg(addr.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().expect("spawn meshcall-relay");

        // Ждём, пока relay забиндит сокет (иначе connect → ConnectionRefused).
        for _ in 0..100 {
            if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        RelayProc {
            child: Some(child),
            url: format!("ws://{}", addr),
        }
    }
}

impl Drop for RelayProc {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Connect + nonce-challenge + Register. Возвращает поток ПОСЛЕ Registered
/// (flush очереди идёт следом — отдельным чтением).
async fn register(url: &str, key: &IdentityKey) -> Ws {
    let (mut ws, _) = connect_async(url).await.expect("connect to relay");
    // Сервер сразу шлёт Nonce.
    let nonce = loop {
        let msg = ws.next().await.expect("stream").expect("ws error");
        match msg {
            Message::Binary(b) => match decode_event(&b).expect("decode_event") {
                RelayEvent::Nonce { nonce } => break nonce,
                other => panic!("ожидали Nonce, получили {other:?}"),
            },
            other => panic!("ожидали Binary, получили {other:?}"),
        }
    };
    let reg = register_frame(key, key.peer_id(), nonce).expect("register_frame");
    ws.send(Message::Binary(reg.into())).await.expect("send Register");
    // Ждём Registered.
    loop {
        let msg = ws.next().await.expect("stream").expect("ws error");
        match msg {
            Message::Binary(b) => match decode_event(&b).expect("decode_event") {
                RelayEvent::Registered => break,
                other => panic!("ожидали Registered, получили {other:?}"),
            },
            other => panic!("ожидали Binary, получили {other:?}"),
        }
    }
    ws
}

/// Отправить RelayCtl-конверт (FounderAuth и прочие).
async fn send_ctl(ws: &mut Ws, ctl: RelayCtl) {
    let bytes = mc_relay::encode(&ctl).expect("encode ctl");
    ws.send(Message::Binary(bytes.into())).await.expect("send ctl");
}

/// Отправить Wire-кадр как Data{to} (None — broadcast).
async fn send_wire(ws: &mut Ws, to: Option<PeerId>, msg: &Wire) {
    let ctl = RelayCtl::Data {
        to,
        frame: encode(msg),
    };
    let bytes = mc_relay::encode(&ctl).expect("encode ctl");
    ws.send(Message::Binary(bytes.into())).await.expect("send Data");
}

/// Следующее событие с таймаутом. None — таймаут/закрытие/мусор.
async fn next_event(ws: &mut Ws, timeout: Duration) -> Option<RelayEvent> {
    match tokio::time::timeout(timeout, ws.next()).await {
        Ok(Some(Ok(Message::Binary(b)))) => decode_event(&b).ok(),
        _ => None,
    }
}

#[tokio::test]
async fn chat_to_offline_is_queued_and_delivered() {
    let relay = RelayProc::start();
    let a = IdentityKey::generate();
    let b = IdentityKey::generate();
    let b_id = b.peer_id();
    let a_id = a.peer_id();

    // A онлайн, B оффлайн.
    let mut ws_a = register(&relay.url, &a).await;

    // A шлёт личку B (B не зарегистрирован) — должна встать на очередь.
    let text = "привет, это оффлайн-сообщение";
    let id = 4242u64;
    send_wire(
        &mut ws_a,
        Some(b_id),
        &Wire::Chat {
            from: a_id,
            chat: ChatTag::Personal(b_id),
            text: text.to_string(),
            id,
        },
    )
    .await;

    // A получает Offline{to: B}.
    let ev = next_event(&mut ws_a, Duration::from_secs(2))
        .await
        .expect("Offline event для отправителя");
    match ev {
        RelayEvent::Offline { to } => assert_eq!(to, b_id),
        other => panic!("ожидали Offline, получили {other:?}"),
    }

    // B приходит онлайн — накопленное должно доставиться.
    let mut ws_b = register(&relay.url, &b).await;
    let ev = next_event(&mut ws_b, Duration::from_secs(2))
        .await
        .expect("доставленное сообщение");
    match ev {
        RelayEvent::Data { from, frame } => {
            assert_eq!(from, a_id);
            match decode(&frame).expect("decode chat") {
                Wire::Chat {
                    from: f,
                    chat,
                    text: t,
                    id: i,
                } => {
                    assert_eq!(f, a_id);
                    assert_eq!(chat, ChatTag::Personal(b_id));
                    assert_eq!(t.as_str(), text);
                    assert_eq!(i, id);
                }
                other => panic!("ожидали Chat, получили {other:?}"),
            }
        }
        other => panic!("ожидали Data, получили {other:?}"),
    }
}

#[tokio::test]
async fn ring_to_offline_is_not_queued() {
    let relay = RelayProc::start();
    let a = IdentityKey::generate();
    let c = IdentityKey::generate();
    let c_id = c.peer_id();
    let a_id = a.peer_id();

    let mut ws_a = register(&relay.url, &a).await;

    // A звонит оффлайн C (Ring) — НЕ должен копиться.
    send_wire(&mut ws_a, Some(c_id), &Wire::Ring { from: a_id }).await;

    // A получает Offline{to: C}.
    let ev = next_event(&mut ws_a, Duration::from_secs(2))
        .await
        .expect("Offline event");
    assert!(matches!(ev, RelayEvent::Offline { .. }));

    // C приходит онлайн — Ring доставляться не должен (старый ринг = шум).
    let mut ws_c = register(&relay.url, &c).await;
    let ev = next_event(&mut ws_c, Duration::from_millis(500)).await;
    if let Some(RelayEvent::Data { from, .. }) = ev {
        panic!("Ring протёк в очередь: Data от {from:?}");
    }
    // Иначе (None/таймаут или иной event) — Ring не скопился, ок.
}

#[tokio::test]
async fn delete_to_offline_is_queued_and_delivered() {
    let relay = RelayProc::start();
    let a = IdentityKey::generate();
    let b = IdentityKey::generate();
    let b_id = b.peer_id();
    let a_id = a.peer_id();

    let mut ws_a = register(&relay.url, &a).await;

    // A удаляет своё сообщение у B (B оффлайн) — Delete копится.
    let id = 99u64;
    send_wire(
        &mut ws_a,
        Some(b_id),
        &Wire::Delete {
            from: a_id,
            chat: ChatTag::Personal(b_id),
            id,
        },
    )
    .await;

    let ev = next_event(&mut ws_a, Duration::from_secs(2))
        .await
        .expect("Offline event");
    assert!(matches!(ev, RelayEvent::Offline { .. }));

    // B приходит онлайн — Delete доставляется.
    let mut ws_b = register(&relay.url, &b).await;
    let ev = next_event(&mut ws_b, Duration::from_secs(2))
        .await
        .expect("доставленный delete");
    match ev {
        RelayEvent::Data { from, frame } => {
            assert_eq!(from, a_id);
            match decode(&frame).expect("decode delete") {
                Wire::Delete { from: f, chat, id: i } => {
                    assert_eq!(f, a_id);
                    assert_eq!(chat, ChatTag::Personal(b_id));
                    assert_eq!(i, id);
                }
                other => panic!("ожидали Delete, получили {other:?}"),
            }
        }
        other => panic!("ожидали Data, получили {other:?}"),
    }
}

/// Смоук против боевого relay (VPS): запускается только при заданном
/// `MC_RELAY_REMOTE=wss://…`. Проверяет queue на реально задеплоенном бинаре.
#[tokio::test]
async fn remote_smoke_queues_offline_chat() {
    let Ok(url) = std::env::var("MC_RELAY_REMOTE") else {
        eprintln!("MC_RELAY_REMOTE не задан — скип");
        return;
    };
    // Тестовый бинарь не тянет инсталлятор провайдера из графа приложения.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let relay = RelayProc {
        child: None,
        url,
    };
    let a = IdentityKey::generate();
    let b = IdentityKey::generate();
    let b_id = b.peer_id();
    let a_id = a.peer_id();

    let mut ws_a = register(&relay.url, &a).await;

    let text = "remote-smoke";
    let id = 1u64;
    send_wire(
        &mut ws_a,
        Some(b_id),
        &Wire::Chat {
            from: a_id,
            chat: ChatTag::Personal(b_id),
            text: text.to_string(),
            id,
        },
    )
    .await;

    let ev = next_event(&mut ws_a, Duration::from_secs(5))
        .await
        .expect("Offline event для отправителя");
    match ev {
        RelayEvent::Offline { to } => assert_eq!(to, b_id),
        other => panic!("ожидали Offline, получили {other:?}"),
    }

    // B регистрируется — backlog должен приехать (событий может быть
    // несколько: фильтруем до нужного Data).
    let mut ws_b = register(&relay.url, &b).await;
    let mut delivered = false;
    for _ in 0..10 {
        let Some(ev) = next_event(&mut ws_b, Duration::from_secs(5)).await else {
            break;
        };
        if let RelayEvent::Data { from, frame } = ev {
            if from != a_id {
                continue;
            }
            match decode(&frame).expect("decode chat") {
                Wire::Chat { text: t, .. } => {
                    assert_eq!(t.as_str(), text);
                    delivered = true;
                    break;
                }
                other => panic!("ожидали Chat, получили {other:?}"),
            }
        }
    }
    assert!(delivered, "backlog не доставился боевому relay");
}

// ─────────────── founder auth (VPS = единственная власть) ───────────────

#[tokio::test]
async fn founder_auth_wrong_secret_rejected() {
    let relay = RelayProc::start_founder();
    let k = IdentityKey::generate();
    let mut ws = register(&relay.url, &k).await;

    send_ctl(
        &mut ws,
        RelayCtl::FounderAuth {
            secret: "неверный-секрет".into(),
            name: "attacker".into(),
        },
    )
    .await;

    let ev = next_event(&mut ws, Duration::from_secs(2))
        .await
        .expect("FounderResult");
    match ev {
        RelayEvent::FounderResult { vouch, reason } => {
            assert!(vouch.is_none(), "секрет не подошёл, но vouche выдан");
            assert_eq!(reason.as_deref(), Some("неверный секрет"));
        }
        other => panic!("ожидали FounderResult, получили {other:?}"),
    }
}

#[tokio::test]
async fn founder_auth_unset_env_fail_closed() {
    // Relay без MC_FOUNDER_SECRET/ROOT_KEY: любой запрос — отказ.
    let relay = RelayProc::start_no_founder_env();
    let k = IdentityKey::generate();
    let mut ws = register(&relay.url, &k).await;

    send_ctl(
        &mut ws,
        RelayCtl::FounderAuth {
            secret: "любой-секрет".into(),
            name: "anyone".into(),
        },
    )
    .await;

    let ev = next_event(&mut ws, Duration::from_secs(2))
        .await
        .expect("FounderResult");
    match ev {
        RelayEvent::FounderResult { vouch, reason } => {
            assert!(vouch.is_none());
            assert_eq!(
                reason.as_deref(),
                Some("авторизация основателя не настроена на сервере")
            );
        }
        other => panic!("ожидали FounderResult, получили {other:?}"),
    }
}

#[tokio::test]
async fn founder_auth_correct_secret_signs_vouch() {
    let relay = RelayProc::start_founder();
    let k = IdentityKey::generate();
    let mut ws = register(&relay.url, &k).await;

    send_ctl(
        &mut ws,
        RelayCtl::FounderAuth {
            secret: TEST_FOUNDER_SECRET.into(),
            name: "тест-основатель".into(),
        },
    )
    .await;

    let ev = next_event(&mut ws, Duration::from_secs(2))
        .await
        .expect("FounderResult");
    let v = match ev {
        RelayEvent::FounderResult { vouch, reason } => {
            assert_eq!(reason, None);
            vouch.expect("vouche должен быть подписан")
        }
        other => panic!("ожидали FounderResult, получили {other:?}"),
    };

    assert_eq!(v.target, k.peer_id());
    // Подпись вручную: test-root ≠ FOUNDER_ROOT_PUB, поэтому v.verify()
    // на запечённом публичном ключе обязана быть false (chokepoint работает).
    let seed: [u8; 32] = {
        let mut arr = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            let nib = |b: u8| match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                _ => 0,
            };
            arr[i] = (nib(TEST_ROOT_SEED_HEX.as_bytes()[2 * i]) << 4)
                | nib(TEST_ROOT_SEED_HEX.as_bytes()[2 * i + 1]);
            i += 1;
        }
        arr
    };
    let root = IdentityKey::from_bytes(&seed);
    assert_eq!(v.creator_pub, root.public(), "подписал не тот ключ");
    let mut payload = Vec::with_capacity(41);
    payload.extend_from_slice(&v.target.0);
    payload.extend_from_slice(&v.ts.to_be_bytes());
    payload.push(v.level);
    let arr: [u8; 64] = v.sig.as_slice().try_into().expect("sig 64 байта");
    let sig = ed25519_dalek::Signature::from_bytes(&arr);
    assert!(
        IdentityKey::verify(&v.creator_pub, &payload, &sig).is_ok(),
        "подпись vouche невалидна"
    );
    // Запечённый FOUNDER_ROOT_PUB не совпадает с тестовым root — verify()
    // на клиенте отклонит такой vouche (самоподписанные ключи мертвы).
    assert!(!v.verify());
}

#[tokio::test]
async fn founder_auth_bruteforce_disconnects() {
    // FOUNDER_MAX_ATTEMPTS = 5: 5 отказов, на 6-й — разъединение.
    let relay = RelayProc::start_founder();
    let k = IdentityKey::generate();
    let mut ws = register(&relay.url, &k).await;

    for _ in 0..5 {
        send_ctl(
            &mut ws,
            RelayCtl::FounderAuth {
                secret: "нет".into(),
                name: "x".into(),
            },
        )
        .await;
        let ev = next_event(&mut ws, Duration::from_secs(2))
            .await
            .expect("отказ на попытку");
        assert!(matches!(ev, RelayEvent::FounderResult { .. }));
    }

    // 6-я попытка: сервер рвёт соединение без ответа.
    send_ctl(
        &mut ws,
        RelayCtl::FounderAuth {
            secret: "нет".into(),
            name: "x".into(),
        },
    )
    .await;
    let ev = next_event(&mut ws, Duration::from_secs(2)).await;
    assert!(ev.is_none(), "после лимита попыток соединение должно закрыться");
}

/// Смоук против боевого relay (VPS): `MC_RELAY_REMOTE` + `MC_RELAY_FOUNDER_SECRET`.
/// Позитивный e2e: боевой сервер подписывает vouche корневым ключом, и
/// запечённый FOUNDER_ROOT_PUB его принимает (verify() == true).
#[tokio::test]
async fn remote_founder_auth_verifies_under_baked_root() {
    let Ok(url) = std::env::var("MC_RELAY_REMOTE") else {
        eprintln!("MC_RELAY_REMOTE не задан — скип");
        return;
    };
    let Ok(secret) = std::env::var("MC_RELAY_FOUNDER_SECRET") else {
        eprintln!("MC_RELAY_FOUNDER_SECRET не задан — скип");
        return;
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let relay = RelayProc {
        child: None,
        url,
    };
    let k = IdentityKey::generate();
    let mut ws = register(&relay.url, &k).await;

    send_ctl(
        &mut ws,
        RelayCtl::FounderAuth {
            secret,
            name: "smoke".into(),
        },
    )
    .await;

    let ev = next_event(&mut ws, Duration::from_secs(10))
        .await
        .expect("FounderResult от боевого relay");
    let v = match ev {
        RelayEvent::FounderResult { vouch, reason } => {
            vouch.unwrap_or_else(|| panic!("боевой relay отказал: {reason:?}"))
        }
        other => panic!("ожидали FounderResult, получили {other:?}"),
    };
    assert_eq!(v.target, k.peer_id());
    assert!(
        v.verify(),
        "vouche боевого relay не прошёл verify() под FOUNDER_ROOT_PUB"
    );
}

/// Мой уровень верификации: CheckMyVerification → MyVerification.
async fn my_level(ws: &mut Ws) -> u8 {
    send_ctl(ws, RelayCtl::CheckMyVerification).await;
    match next_event(ws, Duration::from_secs(2)).await {
        Some(RelayEvent::MyVerification { level }) => level,
        other => panic!("ожидали MyVerification, получили {other:?}"),
    }
}

/// Выдать уровень: VerifyUser → VerificationResult.
async fn verify(ws: &mut Ws, target: PeerId, level: u8) -> RelayEvent {
    send_ctl(ws, RelayCtl::VerifyUser { target, level }).await;
    next_event(ws, Duration::from_secs(2))
        .await
        .expect("VerificationResult")
}

/// Полный цикл верификации (deadlock-fix): FounderAuth ставит основателю
/// уровень 2 в реестр (иначе verifier_level < 2 → отказ верификации);
/// основатель выдаёт уровень 1 обычному пиру и уровень 2 модератору;
/// модератор НЕ может назначить уровень 2; CheckMyVerification отражает
/// уровни; назначение уровня 0 / >2 и выше своего — отказ.
#[tokio::test]
async fn verification_flow_founder_grants_levels() {
    let relay = RelayProc::start_founder();

    // Основатель: Register → FounderAuth (успех) → уровень 2 в реестре.
    let founder = IdentityKey::generate();
    let mut fws = register(&relay.url, &founder).await;
    send_ctl(
        &mut fws,
        RelayCtl::FounderAuth {
            secret: TEST_FOUNDER_SECRET.into(),
            name: "тест-основатель".into(),
        },
    )
    .await;
    let ev = next_event(&mut fws, Duration::from_secs(2))
        .await
        .expect("FounderResult");
    assert!(
        matches!(ev, RelayEvent::FounderResult { vouch: Some(_), reason: None }),
        "founder auth: {ev:?}"
    );
    assert_eq!(my_level(&mut fws).await, 2, "основатель должен видеть свой уровень 2");

    // Обычный пир: уровень 0.
    let target = IdentityKey::generate();
    let mut tws = register(&relay.url, &target).await;
    assert_eq!(my_level(&mut tws).await, 0, "до верификации уровень 0");

    // Кандидат в модераторы: уровень 0.
    let cand = IdentityKey::generate();
    let mut cws = register(&relay.url, &cand).await;
    assert_eq!(my_level(&mut cws).await, 0);

    // Основатель выдаёт target уровень 1 → успех, target видит 1.
    match verify(&mut fws, target.peer_id(), 1).await {
        RelayEvent::VerificationResult { target: t, level, success, reason } => {
            assert_eq!(t, target.peer_id());
            assert_eq!(level, 1);
            assert!(success, "verify target→1: {reason:?}");
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
    assert_eq!(my_level(&mut tws).await, 1);

    // Основатель выдаёт кандидату уровень 2 → успех (он в founders).
    match verify(&mut fws, cand.peer_id(), 2).await {
        RelayEvent::VerificationResult { level, success, reason, .. } => {
            assert_eq!(level, 2);
            assert!(success, "verify cand→2: {reason:?}");
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
    assert_eq!(my_level(&mut cws).await, 2);

    // Кандидат-модератор (уровень 2) верифицирует target уровень 1 → успех.
    match verify(&mut cws, target.peer_id(), 1).await {
        RelayEvent::VerificationResult { success, reason, .. } => {
            assert!(success, "moderator verify target→1: {reason:?}");
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }

    // Кандидат-модератор НЕ основатель: уровень 2 — отказ.
    match verify(&mut cws, target.peer_id(), 2).await {
        RelayEvent::VerificationResult { success, reason, .. } => {
            assert!(!success, "модератор не должен назначать уровень 2");
            assert_eq!(reason.as_deref(), Some("только основатель может назначить уровень 2"));
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
    // Уровень target не пострадал от отказа.
    assert_eq!(my_level(&mut tws).await, 1);

    // Уровень 0 и уровень выше 2 — отказ.
    match verify(&mut fws, target.peer_id(), 0).await {
        RelayEvent::VerificationResult { success, .. } => {
            assert!(!success, "уровень 0 — отказ");
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
    match verify(&mut fws, target.peer_id(), 3).await {
        RelayEvent::VerificationResult { success, .. } => {
            assert!(!success, "уровень 3 — отказ");
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
    assert_eq!(my_level(&mut tws).await, 1, "отказы не меняют уровень");

    // Пир без прав (уровень 0) не может верифицировать никого.
    match verify(&mut tws, cand.peer_id(), 1).await {
        RelayEvent::VerificationResult { success, reason, .. } => {
            assert!(!success, "пир без прав не верифицирует");
            assert_eq!(reason.as_deref(), Some("недостаточно прав для верификации"));
        }
        other => panic!("ожидали VerificationResult, получили {other:?}"),
    }
}

/// Уровни верификации переживают перезапуск relay (MC_VERIFICATION_FILE):
/// после рестарта CheckMyVerification отдаёт сохранённые уровни.
#[tokio::test]
async fn verification_levels_persist_across_restart() {
    let dir = std::env::temp_dir().join(format!("mc-verify-persist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("verification.txt");

    // Relay №1: founder auth + verify target → уровень 1 (запись на диск).
    let target = IdentityKey::generate();
    {
        let relay = RelayProc::start_founder_with_verification_file(&file);
        let founder = IdentityKey::generate();
        let mut fws = register(&relay.url, &founder).await;
        send_ctl(
            &mut fws,
            RelayCtl::FounderAuth {
                secret: TEST_FOUNDER_SECRET.into(),
                name: "тест-основатель".into(),
            },
        )
        .await;
        next_event(&mut fws, Duration::from_secs(2))
            .await
            .expect("FounderResult");

        match verify(&mut fws, target.peer_id(), 1).await {
            RelayEvent::VerificationResult { success, reason, .. } => {
                assert!(success, "verify target→1: {reason:?}");
            }
            other => panic!("ожидали VerificationResult, получили {other:?}"),
        }
        assert!(file.exists(), "файл верификации должен появиться");
    // drop relay — уровни остаются на диске
    }

    // Relay №2 (тот же файл): уровень target восстановлен из диска.
    let relay2 = RelayProc::start_founder_with_verification_file(&file);
    let mut tws = register(&relay2.url, &target).await;
    assert_eq!(my_level(&mut tws).await, 1, "уровень должен пережить рестарт");
}