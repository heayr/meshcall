//! meshcall-relay — сервер-ретранслятор на VPS (WebSocket на 127.0.0.1:8787).
//!
//! Деплой: Traefik на :443 проксирует `ms.nologs.website/relay` -> relay:8787.
//! Наружу не открывается ни одного нового порта: relay слушает только
//! localhost, TLS терминирует Traefik (сертификат домена уже есть).
//!
//! Запуск: `meshcall-relay [listen-addr]` (дефолт 127.0.0.1:8787).
//!
//! Состояние: peer -> соединение. Переподключение ЗАМЕЩАЕТ старое соединение
//! (старый сокет рвётся — старый клиент переподключится с backoff).
//! Watchers: пиры, которым этот пир слал Data; при его.disconnect они
//! получают Offline{to} — звонящий/UI узнаёт, что получатель ушёл.

use anyhow::{Result, bail};
use ed25519_dalek::Signature;
use futures_util::{SinkExt, StreamExt};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{Message as Wire, FounderVouch, PeerId, decode};
use mc_relay::{RelayCtl, RelayEvent, decode_ctl, encode_event};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

/// Живое соединение клиента: канал записи + кик (замена новой сессией).
struct Conn {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    kick: mpsc::UnboundedSender<()>,
    /// Поколение соединения: при замене чистим только самое свежее.
    generation: u64,
}

// ─────────────── store-and-forward (очередь оффлайн-сообщений) ───────────────
//
// Получатель оффлайн -> кадры Chat/Delete копятся на relay и доставляются при
// его следующем Register. Ring/звонки НЕ копятся (старый ринг через часы лишь
// раздражает). Очередь в памяти: при рестарте relay теряется (осознанное
// ограничение — relay только ретранслирует, durable-хранения не делает).

/// Лимит очереди на одного offline-пира: сообщений и суммарных байт.
const QUEUE_MAX_MSGS: usize = 64;
const QUEUE_MAX_BYTES: usize = 256 * 1024;
/// Сколько offline-пиров с очередями держим; сверх — вытесняем самого старого.
const QUEUE_MAX_PEERS: usize = 1000;
/// Время жизни сообщения в очереди (7 суток); просроченное дропаем.
const QUEUE_TTL_SECS: u64 = 7 * 24 * 3600;

/// Максимум FounderAuth-попыток на одно соединение (после — disconnect).
const FOUNDER_MAX_ATTEMPTS: u32 = 5;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Отложенное сообщение для offline-получателя: исходный кадр + время постановки.
struct Queued {
    from: PeerId,
    frame: Vec<u8>,
    ts: u64,
}

#[derive(Default)]
struct State {
    /// peer -> соединение (переподключение замещает старое).
    online: HashMap<PeerId, Conn>,
    /// peer -> watchers (пир-отправители его Data; уведомляем при disconnect).
    watchers: HashMap<PeerId, HashSet<PeerId>>,
    /// peer -> пиров, которым он слал Data (чистим watch-списки при disconnect).
    watching: HashMap<PeerId, HashSet<PeerId>>,
    /// offline-пир -> отложенные Chat/Delete (store-and-forward).
    queue: HashMap<PeerId, VecDeque<Queued>>,
    // ─── основатель (VPS = единственная власть) ───
    /// Реестр основателей: peer_id -> ник (в памяти; переживает только пока
    /// жив процесс — vouche персистентны у клиентов, реестр лишь учёт).
    founders: HashMap<PeerId, String>,
    /// Уровни верификации пиров: peer_id -> уровень (1 = пользователь, 2 = модератор).
    /// Персистентны в verification_file (MC_VERIFICATION_FILE, строки «hex:level»);
    /// без env — только в памяти (как раньше).
    verification_levels: HashMap<PeerId, u8>,
    /// Файл персистентности verification_levels; None — не сохраняем.
    verification_file: Option<std::path::PathBuf>,
    /// Root-ключ (seed из MC_FOUNDER_ROOT_KEY): только он подписывает vouche.
    root_key: Option<IdentityKey>,
    /// Сектер регистрации основателя (MC_FOUNDER_SECRET); None — auth выключена.
    founder_secret: Option<String>,
}

impl State {
    /// Поставить кадр на очередь offline-пиру. В очередь берём только текст и
    /// удаление (Ring/звонки не храним). Лимиты: per-peer 64 msgs / 256 KiB,
    /// TTL 7 суток; при переполнении дропаем старые, чтобы влезло новое.
    fn queue_for_offline(&mut self, target: PeerId, from: PeerId, frame: &[u8]) {
        let keep = matches!(
            decode(frame),
            Ok(Wire::Chat { .. }) | Ok(Wire::Delete { .. })
        );
        if !keep {
            return;
        }
        let ts = now_secs();
        let q = self.queue.entry(target).or_default();
        // вытесняем просроченное из головы (старое -> новое)
        while let Some(front) = q.front() {
            if ts.saturating_sub(front.ts) >= QUEUE_TTL_SECS {
                q.pop_front();
            } else {
                break;
            }
        }
        // лимит по числу и байтам: дропаем старые, пока новое не влезет
        let mut bytes: usize = q.iter().map(|m| m.frame.len()).sum();
        while q.len() >= QUEUE_MAX_MSGS || bytes + frame.len() > QUEUE_MAX_BYTES {
            match q.pop_front() {
                Some(m) => bytes = bytes.saturating_sub(m.frame.len()),
                None => break,
            }
        }
        q.push_back(Queued {
            from,
            frame: frame.to_vec(),
            ts,
        });
        // общий лимит пиров: вытесняем самого «старого» по первому сообщению
        if self.queue.len() > QUEUE_MAX_PEERS {
            self.evict_oldest_queue();
        }
    }

    /// Вытеснить пир с самым старым первым сообщением в очереди.
    fn evict_oldest_queue(&mut self) {
        let mut oldest: Option<(PeerId, u64)> = None;
        for (pid, q) in self.queue.iter() {
            if let Some(front) = q.front() {
                match oldest {
                    Some((_, ts)) if ts <= front.ts => {}
                    _ => oldest = Some((*pid, front.ts)),
                }
            }
        }
        if let Some((pid, _)) = oldest {
            self.queue.remove(&pid);
        }
    }

    /// Доставить накопленную очередь при регистрации пира (store-and-forward).
    /// Просроченное дропаем; остальное шлём как обычный Data{from, frame}.
    fn flush_queue(&mut self, pid: PeerId, tx: &mpsc::UnboundedSender<Vec<u8>>) {
        let Some(queue) = self.queue.remove(&pid) else {
            return;
        };
        let now = now_secs();
        for m in queue {
            if now.saturating_sub(m.ts) >= QUEUE_TTL_SECS {
                continue;
            }
            if let Some(bytes) = encode_event(&RelayEvent::Data {
                from: m.from,
                frame: m.frame,
            }) {
                let _ = tx.send(bytes);
            }
        }
    }
}

/// Секретное сравнение без раннего выхода (постоянное время по длине).
fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// hex (64 симв.) -> 32 байта ed25519-сида.
fn hex_decode32(hex: &str) -> Option<[u8; 32]> {
    let b = hex.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (hex_nib(b[2 * i])? << 4) | hex_nib(b[2 * i + 1])?;
        i += 1;
    }
    Some(out)
}

fn hex_nib(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Уровни верификации с диска (строки «peer_id_hex:level»). Fail-open:
/// нет файла / мусор — пустая карта, только лог.
fn load_verification_levels(path: &std::path::Path) -> HashMap<PeerId, u8> {
    let mut map = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        let Some((hex, level)) = line.trim().split_once(':') else {
            continue;
        };
        let Some(bytes) = hex_decode32(hex) else {
            continue;
        };
        let Ok(level) = level.trim().parse::<u8>() else {
            continue;
        };
        if level == 0 || level > 2 {
            continue;
        }
        map.insert(PeerId(bytes), level);
    }
    map
}

/// Сохранить уровни на диск (сортировка по hex — стабильный файл).
fn save_verification_levels(path: &std::path::Path, levels: &HashMap<PeerId, u8>) {
    let mut entries: Vec<(&PeerId, &u8)> = levels.iter().collect();
    entries.sort_by_key(|(pid, _)| pid.to_hex());
    let mut out = String::new();
    for (pid, level) in entries {
        out.push_str(&pid.to_hex());
        out.push(':');
        out.push_str(&level.to_string());
        out.push('\n');
    }
    if let Err(e) = std::fs::write(path, out) {
        tracing::warn!("verification: не удалось записать {}: {e}", path.display());
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let listen = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8787".to_string());
    // Founder auth: MC_FOUNDER_ROOT_KEY (hex seed, эквивалент FOUNDER_ROOT_PUB)
    // + MC_FOUNDER_SECRET. Без обоих auth fail-closed: FounderAuth получает
    // отказ, vouche не подписывает никто — self-appoint невозможен.
    let root_key = std::env::var("MC_FOUNDER_ROOT_KEY")
        .ok()
        .and_then(|h| hex_decode32(h.trim()).map(|b| IdentityKey::from_bytes(&b)));
    let founder_secret = std::env::var("MC_FOUNDER_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if root_key.is_none() || founder_secret.is_none() {
        tracing::warn!("founder auth ВЫКЛЮЧЕН: нужны MC_FOUNDER_SECRET и MC_FOUNDER_ROOT_KEY");
    } else {
        tracing::info!("founder auth включена");
    }
    // Уровни верификации: MC_VERIFICATION_FILE — файл «hex:level» (строки).
    // Без env — уровни живут только в памяти (как раньше).
    let verification_file = std::env::var("MC_VERIFICATION_FILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let mut st = State::default();
    st.root_key = root_key;
    st.founder_secret = founder_secret;
    if let Some(path) = &verification_file {
        st.verification_levels = load_verification_levels(path);
    }
    st.verification_file = verification_file;
    let state = Arc::new(Mutex::new(st));
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        let listener = TcpListener::bind(&listen).await?;
        tracing::info!("relay: слушаю {listen}");
        loop {
            let (socket, addr) = match listener.accept().await {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!("accept: {e}");
                    continue;
                }
            };
            let state = state.clone();
            tokio::spawn(async move {
                match accept_async(socket).await {
                    Ok(ws) => {
                        if let Err(e) = handle_conn(ws, state).await {
                            tracing::debug!("conn {addr}: {e:#}");
                        }
                    }
                    Err(e) => tracing::debug!("handshake {addr}: {e}"),
                }
            });
        }
    })
}

/// Обработка одного WebSocket-соединения: nonce -> Register -> Data-маршрутизация.
async fn handle_conn(ws: WebSocketStream<TcpStream>, state: Arc<Mutex<State>>) -> Result<()> {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (kick_tx, mut kick_rx) = mpsc::unbounded_channel::<()>();
    // writer-таск: все отправки в сокет только через него (sink не Clone).
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                bytes = rx.recv() => match bytes {
                    Some(b) => {
                        if sink.send(Message::Binary(b.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = kick_rx.recv() => break, // вытеснен новой сессией
            }
        }
    });

    // nonce-challenge: сразу шлём нонс, ждём Register.
    let mut nonce = [0u8; 32];
    rand::Rng::fill(&mut rand::rng(), &mut nonce);
    match encode_event(&RelayEvent::Nonce { nonce }) {
        Some(b) => {
            if tx.send(b).is_err() {
                writer.abort();
                return Ok(());
            }
        }
        None => {
            writer.abort();
            return Ok(());
        }
    }

    let mut peer_id: Option<PeerId> = None;
    let mut generation: u64 = 0;
    let mut founder_attempts: u32 = 0;
    while let Some(msg) = stream.next().await {
        let msg = msg?;
        match msg {
            Message::Binary(b) => match decode_ctl(&b) {
                Ok(RelayCtl::Register { peer_id: pid, pubkey, sig, nonce: n }) if peer_id.is_none() => {
                    if let Err(e) = verify_register(pid, pubkey, &sig, n, nonce) {
                        tracing::warn!("relay: Register отклонён: {e}");
                        break; // не прошли auth — рвём (не даём флудить)
                    }
                    generation = register(&state, pid, tx.clone(), kick_tx.clone());
                    peer_id = Some(pid);
                    if let Some(bytes) = encode_event(&RelayEvent::Registered) {
                        let _ = tx.send(bytes);
                    }
                    // store-and-forward: доставляем накопленные offline-сообщения
                    // (после Registered — получатель уже «онлайн»)
                    state.lock().unwrap().flush_queue(pid, &tx);
                    // если у пира уже есть уровень верификации — шлём MyVerification
                    let my_level = state.lock().unwrap().verification_levels.get(&pid).copied().unwrap_or(0);
                    if my_level > 0 {
                        if let Some(b) = encode_event(&RelayEvent::MyVerification { level: my_level }) {
                            let _ = tx.send(b);
                        }
                    }
                    tracing::info!("relay: зарегистрирован {} (generation {generation}, level {my_level})", pid);
                }
                Ok(RelayCtl::Data { to, frame }) if peer_id.is_some() => {
                    route(&state, peer_id.unwrap(), to, frame, &tx);
                }
                Ok(RelayCtl::FounderAuth { secret, name }) if peer_id.is_some() => {
                    // лимит попыток на соединение: после — рвём (anti-bruteforce)
                    founder_attempts += 1;
                    if founder_attempts > FOUNDER_MAX_ATTEMPTS {
                        tracing::warn!("relay: {} — лимит FounderAuth, разъединяю", peer_id.unwrap());
                        break;
                    }
                    let ev = handle_founder_auth(&state, peer_id.unwrap(), &secret, &name);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::VerifyUser { target, level }) if peer_id.is_some() => {
                    let ev = handle_verify_user(&state, peer_id.unwrap(), target, level);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::CheckMyVerification) if peer_id.is_some() => {
                    let level = state.lock().unwrap().verification_levels.get(&peer_id.unwrap()).copied().unwrap_or(0);
                    if let Some(b) = encode_event(&RelayEvent::MyVerification { level }) {
                        let _ = tx.send(b);
                    }
                }
                // всё остальное (повторный Register, Data до авторизации,
                // мусор) — молча дропаем с debug-логом.
                Ok(_) => tracing::debug!("relay: неожиданный конверт — дроп"),
                Err(e) => tracing::debug!("relay: плохой конверт: {e}"),
            },
            Message::Close(_) => break,
            // Ping автоматически понгается внутри tungstenite.
            _ => {}
        }
    }
    writer.abort();
    if let Some(pid) = peer_id {
        cleanup(&state, pid, generation);
        tracing::info!("relay: {} отключился", pid);
    }
    Ok(())
}

/// Auth Register: sha256(pubkey)==peer_id + подпись над peer_id||nonce +
/// нонс совпадает с выданным на этом соединении.
fn verify_register(
    pid: PeerId,
    pubkey: [u8; 32],
    sig: &[u8],
    nonce: [u8; 32],
    expected: [u8; 32],
) -> Result<()> {
    if nonce != expected {
        bail!("nonce mismatch");
    }
    let hash: [u8; 32] = Sha256::digest(pubkey).into();
    if hash != pid.0 {
        bail!("pubkey не соответствует peer_id");
    }
    let arr: [u8; 64] = sig.try_into().map_err(|_| anyhow::anyhow!("длина подписи"))?;
    let s = Signature::from_bytes(&arr);
    let mut payload = Vec::with_capacity(64);
    payload.extend_from_slice(&pid.0);
    payload.extend_from_slice(&nonce);
    IdentityKey::verify(&pubkey, &payload, &s)?;
    Ok(())
}

/// FounderAuth: сверка секрета (constant-time) + подпись vouche root-ключом.
/// Fail-closed: без настроенных env — отказ; сектер неверен — отказ.
/// Успех: vouche подписан root-ключом, peer добавлен в реестр основателей.
fn handle_founder_auth(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    secret: &str,
    name: &str,
) -> RelayEvent {
    let mut st = state.lock().unwrap();
    match (&st.founder_secret, &st.root_key) {
        (Some(sec), Some(key)) if ct_eq(secret, sec) => {
            let vouch = FounderVouch::sign(key, pid, 2); // основатель = уровень 2
            st.founders.insert(pid, name.trim().to_string());
            // Уровень 2 в реестр верификации — иначе основатель не сможет
            // верифицировать других (verifier_level < 2 → отказ).
            st.verification_levels.insert(pid, 2);
            if let Some(path) = &st.verification_file {
                save_verification_levels(path, &st.verification_levels);
            }
            tracing::info!("relay: {} авторизован как основатель", pid);
            RelayEvent::FounderResult {
                vouch: Some(vouch),
                reason: None,
            }
        }
        (None, _) => RelayEvent::FounderResult {
            vouch: None,
            reason: Some("авторизация основателя не настроена на сервере".into()),
        },
        _ => {
            tracing::warn!("relay: неверный секрет от {} — отказ", pid);
            RelayEvent::FounderResult {
                vouch: None,
                reason: Some("неверный секрет".into()),
            }
        }
    }
}

/// VerifyUser: верифицировать может только пир с уровнем ≥2 (модератор или
/// основатель); уровень 2 назначает только основатель (в реестре founders);
/// выше своего уровня назначить нельзя.
/// Успех: запись в verification_levels (+ файл, если настроен) и
/// VerificationResult.
fn handle_verify_user(
    state: &Arc<Mutex<State>>,
    verifier: PeerId,
    target: PeerId,
    level: u8,
) -> RelayEvent {
    if level == 0 || level > 2 {
        return RelayEvent::VerificationResult {
            target,
            level,
            success: false,
            reason: Some("уровень должен быть 1 или 2".into()),
        };
    }
    let mut st = state.lock().unwrap();
    let verifier_level = st.verification_levels.get(&verifier).copied().unwrap_or(0);
    // Верифицировать может только пир с уровнем ≥2 (модератор или основатель).
    if verifier_level < 2 {
        return RelayEvent::VerificationResult {
            target,
            level,
            success: false,
            reason: Some("недостаточно прав для верификации".into()),
        };
    }
    if level == 2 && !st.founders.contains_key(&verifier) {
        // Только основатель может выдавать уровень 2
        return RelayEvent::VerificationResult {
            target,
            level,
            success: false,
            reason: Some("только основатель может назначить уровень 2".into()),
        };
    }
    if level > verifier_level {
        return RelayEvent::VerificationResult {
            target,
            level,
            success: false,
            reason: Some("нельзя назначить уровень выше своего".into()),
        };
    }
    st.verification_levels.insert(target, level);
    if let Some(path) = &st.verification_file {
        save_verification_levels(path, &st.verification_levels);
    }
    tracing::info!("relay: {} верифицировал {} как уровень {}", verifier, target, level);
    RelayEvent::VerificationResult {
        target,
        level,
        success: true,
        reason: None,
    }
}

/// Регистрация: замещает старое соединение того же peer_id (старый сокет рвётся).
fn register(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    kick: mpsc::UnboundedSender<()>,
) -> u64 {
    static GEN: AtomicU64 = AtomicU64::new(1);
    let generation = GEN.fetch_add(1, Ordering::Relaxed);
    let mut st = state.lock().unwrap();
    if let Some(old) = st.online.insert(pid, Conn { tx, kick, generation }) {
        let _ = old.kick.send(()); // вытесняем старую сессию
    }
    generation
}

/// Маршрутизация кадра: to=Some(peer) — адресно (watcher + Offline при оффлайне),
/// to=None — broadcast всем кроме отправителя.
fn route(
    state: &Arc<Mutex<State>>,
    from: PeerId,
    to: Option<PeerId>,
    frame: Vec<u8>,
    sender_tx: &mpsc::UnboundedSender<Vec<u8>>,
) {
    if frame.len() > mc_protocol::MAX_FRAME_LEN {
        tracing::debug!("relay: oversized frame от {} — дроп", from);
        return;
    }
    let mut st = state.lock().unwrap();
    match to {
        None => {
            let targets: Vec<(mpsc::UnboundedSender<Vec<u8>>, Vec<u8>)> = st
                .online
                .iter()
                .filter(|(pid, _)| **pid != from)
                .filter_map(|(_, c)| {
                    encode_event(&RelayEvent::Data { from, frame: frame.clone() })
                        .map(|b| (c.tx.clone(), b))
                })
                .collect();
            drop(st);
            for (tx, bytes) in targets {
                let _ = tx.send(bytes);
            }
        }
        Some(target) => {
            if target == from {
                return;
            }
            // копируем tx до мутаций, чтобы не держать borrow st
            let online_tx = st.online.get(&target).map(|c| c.tx.clone());
            match online_tx {
                Some(conn_tx) => {
                    st.watchers.entry(target).or_default().insert(from);
                    st.watching.entry(from).or_default().insert(target);
                    if let Some(bytes) = encode_event(&RelayEvent::Data { from, frame }) {
                        let _ = conn_tx.send(bytes);
                    }
                }
                None => {
                    // получатель не в сети — сразу говорим отправителю
                    if let Some(bytes) = encode_event(&RelayEvent::Offline { to: target }) {
                        let _ = sender_tx.send(bytes);
                    }
                    // store-and-forward: Chat/Delete копим, доставим при Register
                    st.queue_for_offline(target, from, &frame);
                }
            }
        }
    }
}

/// Disconnect: убрать из online, уведомить watchers (Offline), почистить watch-списки.
fn cleanup(state: &Arc<Mutex<State>>, pid: PeerId, generation: u64) {
    let mut st = state.lock().unwrap();
    // если запись уже заменена более новым соединением — не трогаем его
    if st.online.get(&pid).map(|c| c.generation) != Some(generation) {
        return;
    }
    st.online.remove(&pid);
    let watchers: Vec<PeerId> = st
        .watchers
        .remove(&pid)
        .map(|s| s.into_iter().collect())
        .unwrap_or_default();
    for w in &watchers {
        if let Some(conn) = st.online.get(w) {
            if let Some(bytes) = encode_event(&RelayEvent::Offline { to: pid }) {
                let _ = conn.tx.send(bytes);
            }
        }
    }
    let watching: Vec<PeerId> = st
        .watching
        .remove(&pid)
        .map(|s| s.into_iter().collect())
        .unwrap_or_default();
    for t in &watching {
        if let Some(set) = st.watchers.get_mut(t) {
            set.remove(&pid);
        }
    }
}