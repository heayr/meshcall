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
use mc_protocol::PeerId;
use mc_relay::{RelayCtl, RelayEvent, decode_ctl, encode_event};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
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

#[derive(Default)]
struct State {
    /// peer -> соединение (переподключение замещает старое).
    online: HashMap<PeerId, Conn>,
    /// peer -> watchers (пир-отправители его Data; уведомляем при disconnect).
    watchers: HashMap<PeerId, HashSet<PeerId>>,
    /// peer -> пиров, которым он слал Data (чистим watch-списки при disconnect).
    watching: HashMap<PeerId, HashSet<PeerId>>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let listen = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8787".to_string());
    let state = Arc::new(Mutex::new(State::default()));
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
                    tracing::info!("relay: зарегистрирован {} (generation {generation})", pid);
                }
                Ok(RelayCtl::Data { to, frame }) if peer_id.is_some() => {
                    route(&state, peer_id.unwrap(), to, frame, &tx);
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