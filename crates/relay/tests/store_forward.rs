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
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
            l.local_addr().expect("local_addr").port()
        };
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_meshcall-relay"))
            .arg(addr.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn meshcall-relay");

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