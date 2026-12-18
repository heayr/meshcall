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
use argon2::{Algorithm, Argon2, Params, Version};
use ed25519_dalek::Signature;
use futures_util::{SinkExt, StreamExt};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{Message as Wire, FounderVouch, PeerId, decode};
use mc_relay::{RelayCtl, RelayEvent, SyncItem, VerifyRequest, decode_ctl, encode_event};
use serde::{Deserialize, Serialize};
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

// ─────────────── аккаунты (один аккаунт на всех устройствах) ───────────────
//
// Имя+пароль на relay: argon2id-хеш пароля (те же параметры, что client
// recovery.rs), соль 16 байт. Привязка peer_id -> имя аккаунта живёт в
// памяти (переподключение = та же привязка по тому же peer_id; новый
// устройство логинится заново). Гейт записи: Chat/Delete пропускаем только
// верифицированным (уровень ≥2) или пирам с привязанным аккаунтом ≥1.
// История чатов — E2EE блобы (клиент шифрует ключом из пароля; relay видит
// только шифртекст), персистентны в MC_ACCOUNTS_FILE.

/// Имя аккаунта: 3..32 символов, без пробелов. Пароль: 6..128.
const NAME_MIN: usize = 3;
const NAME_MAX: usize = 32;
const PASS_MIN: usize = 6;
const PASS_MAX: usize = 128;
/// Ник: 1..32 символов, без переводов строки.
const NICK_MAX: usize = 32;
/// Максимум Create/Login-попыток на одно соединение (после — disconnect).
const ACCOUNT_MAX_ATTEMPTS: u32 = 10;
/// История на аккаунт: число блобов и суммарные байты (вытесняем старые).
const SYNC_MAX_ITEMS: usize = 10_000;
const SYNC_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Страница SyncFetch: число записей и байты (влезает в MAX_RELAY_LEN).
const SYNC_PAGE_ITEMS: usize = 32;
const SYNC_PAGE_BYTES: usize = 32 * 1024;
/// Период сейва «грязных» аккаунтов на диск.
const ACCOUNTS_SAVE_SECS: u64 = 5;

// ─────────────── онбординг: коды-приглашения + заявки основателю ───────────────
//
// Жёсткий гейт: аккаунт уровнем 0 не попадает в главный UI клиента и не
// пишет (relay-гейт). Верификация двумя путями:
//   1. одноразовый код-приглашение — генерит любой аккаунт уровнем ≥1,
//      активация гасит код и даёт заявителю уровень 1;
//   2. заявка основателю (имя/фамилия/телефон/email) — хранится на relay,
//      основатель одобряет через VerifyAccount (существующий путь).
// Персистентны в MC_ONBOARD_FILE (bincode); без env — только в памяти.

/// Длина кода-приглашения (алфавит без неоднозначных символов 0/O/1/I).
const INVITE_CODE_LEN: usize = 8;
/// Максимум хранимых заявок на верификацию (старые вытесняются).
const REQ_MAX_ITEMS: usize = 256;

/// Одноразовый код-приглашение: аккаунт-эмитент + время генерации.
#[derive(Clone, Serialize, Deserialize)]
struct InviteRec {
    /// аккаунт-эмитент (ключ нижнего регистра)
    issuer: String,
    created: u64,
}

/// Всё онбординг-состояние для персистентности (bincode).
#[derive(Default, Clone, Serialize, Deserialize)]
struct OnboardStore {
    invites: HashMap<String, InviteRec>,
    requests: Vec<VerifyRequest>,
    next_req_id: u64,
}

/// Аккаунт в реестре: ключ — нижний регистр имени; в имени — оригинал.
#[derive(Clone, Serialize, Deserialize)]
struct Account {
    name: String,
    pass_salt: [u8; 16],
    pass_hash: [u8; 32],
    nickname: String,
    /// 0 = не верифицирован, 1 = пользователь, 2 = модератор/основатель.
    level: u8,
    created: u64,
    /// Следующий seq истории (назначается сервером при SyncPush; с 1).
    seq: u64,
    /// E2EE-история: шифртекст-блобы, сервер не знает ключей.
    items: Vec<SyncItem>,
}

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
    // ─── аккаунты (один аккаунт на всех устройствах) ───
    /// Реестр аккаунтов: нижний регистр имени -> Account. Персистентны в
    /// accounts_file (MC_ACCOUNTS_FILE, bincode); без env — только в памяти.
    accounts: HashMap<String, Account>,
    /// peer_id -> имя аккаунта (нижний регистр): один аккаунт — много устройств.
    peer_account: HashMap<PeerId, String>,
    /// Файл персистентности аккаунтов; None — не сохраняем.
    accounts_file: Option<std::path::PathBuf>,
    /// «аккаунты менялись с последнего сейва» — периодический сейвер сбрасывает.
    accounts_dirty: bool,
    // ─── онбординг: коды-приглашения + заявки основателю ───
    /// одноразовые коды: код -> запись (эмитент + время).
    invites: HashMap<String, InviteRec>,
    /// заявки на верификацию (pending + resolved).
    verify_requests: Vec<VerifyRequest>,
    next_req_id: u64,
    /// файл персистентности онбординга (MC_ONBOARD_FILE, bincode); None — память.
    onboard_file: Option<std::path::PathBuf>,
    /// «онбординг менялся с последнего сейва».
    onboard_dirty: bool,
}

impl State {
    /// Поставить кадр на очередь offline-пиру. В очередь берём текст, удаление
    /// и квитанции доставки/прочтения (Ring/звонки не храним). Лимиты: per-peer
    /// 64 msgs / 256 KiB, TTL 7 суток; при переполнении дропаем старые, чтобы
    /// влезло новое.
    fn queue_for_offline(&mut self, target: PeerId, from: PeerId, frame: &[u8]) {
        let keep = matches!(
            decode(frame),
            Ok(Wire::Chat { .. })
                | Ok(Wire::Delete { .. })
                | Ok(Wire::Ack { .. })
                | Ok(Wire::Read { .. })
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
    // Аккаунты: MC_ACCOUNTS_FILE — bincode-реестр (хеш пароля + уровень + E2EE-история).
    let accounts_file = std::env::var("MC_ACCOUNTS_FILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    st.accounts_file = accounts_file.clone();
    if let Some(path) = &accounts_file {
        st.accounts = load_accounts(path);
        tracing::info!("аккаунты: загружено {} из {}", st.accounts.len(), path.display());
    }
    // Онбординг: MC_ONBOARD_FILE — bincode (коды-приглашения + заявки).
    let onboard_file = std::env::var("MC_ONBOARD_FILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    st.onboard_file = onboard_file.clone();
    if let Some(path) = &onboard_file {
        let store = load_onboard(path);
        st.invites = store.invites;
        st.verify_requests = store.requests;
        st.next_req_id = store.next_req_id;
        tracing::info!(
            "онбординг: загружено кодов {} заявок {} из {}",
            st.invites.len(),
            st.verify_requests.len(),
            path.display()
        );
    }
    let state = Arc::new(Mutex::new(st));
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        // Периодический сейв «грязных» аккаунтов (история пушится часто,
        // сейвим пачками раз в ACCOUNTS_SAVE_SECS, а не на каждый SyncPush).
        if state.lock().unwrap().accounts_file.is_some() {
            let saver_state = state.clone();
            tokio::spawn(async move {
                let mut iv = tokio::time::interval(std::time::Duration::from_secs(ACCOUNTS_SAVE_SECS));
                loop {
                    iv.tick().await;
                    let mut st = saver_state.lock().unwrap();
                    if st.accounts_dirty {
                        if let Some(path) = &st.accounts_file {
                            save_accounts(path, &st.accounts);
                        }
                        st.accounts_dirty = false;
                    }
                }
            });
        }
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
    // общий лимит Create/Login-попыток на соединение (anti-bruteforce паролей)
    let mut account_attempts: u32 = 0;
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
                    let pid = peer_id.unwrap();
                    // гейт записи: Chat/Delete — только верифицированным (≥2)
                    // или пирам с привязанным аккаунтом (≥1); остальное — мимо
                    if wire_gate_ok(&state, pid) {
                        route(&state, pid, to, frame, &tx);
                    } else if matches!(decode(&frame), Ok(Wire::Chat { .. }) | Ok(Wire::Delete { .. })) {
                        tracing::debug!("relay: {} — гейт отклонил Chat/Delete", pid);
                        if let Some(b) = encode_event(&RelayEvent::Denied {
                            reason: "аккаунт не верифицирован — вход или создание аккаунта обязательно".into(),
                        }) {
                            let _ = tx.send(b);
                        }
                    } else {
                        route(&state, pid, to, frame, &tx);
                    }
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
                Ok(RelayCtl::CreateAccount { name, pass }) if peer_id.is_some() => {
                    account_attempts += 1;
                    if account_attempts > ACCOUNT_MAX_ATTEMPTS {
                        tracing::warn!("relay: {} — лимит аккаунт-попыток, разъединяю", peer_id.unwrap());
                        break;
                    }
                    let ev = handle_create_account(&state, peer_id.unwrap(), &name, &pass);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::LoginAccount { name, pass }) if peer_id.is_some() => {
                    account_attempts += 1;
                    if account_attempts > ACCOUNT_MAX_ATTEMPTS {
                        tracing::warn!("relay: {} — лимит аккаунт-попыток, разъединяю", peer_id.unwrap());
                        break;
                    }
                    let ev = handle_login_account(&state, peer_id.unwrap(), &name, &pass);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::SetNickname { nickname }) if peer_id.is_some() => {
                    let ev = handle_set_nickname(&state, peer_id.unwrap(), &nickname);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::VerifyAccount { name, level }) if peer_id.is_some() => {
                    let ev = handle_verify_account(&state, peer_id.unwrap(), &name, level);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::SyncPush { items }) if peer_id.is_some() => {
                    handle_sync_push(&state, peer_id.unwrap(), items);
                }
                Ok(RelayCtl::SyncFetch { after_seq }) if peer_id.is_some() => {
                    let items = handle_sync_fetch(&state, peer_id.unwrap(), after_seq);
                    if let Some(b) = encode_event(&RelayEvent::SyncHistory { items }) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::IssueInvite) if peer_id.is_some() => {
                    let ev = handle_issue_invite(&state, peer_id.unwrap());
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::RedeemInvite { code }) if peer_id.is_some() => {
                    let ev = handle_redeem_invite(&state, peer_id.unwrap(), &code);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::RequestVerification { name, surname, phone, email }) if peer_id.is_some() => {
                    let ev = handle_request_verification(&state, peer_id.unwrap(), &name, &surname, &phone, &email);
                    if let Some(b) = encode_event(&ev) {
                        let _ = tx.send(b);
                    }
                }
                Ok(RelayCtl::ListVerifyRequests) if peer_id.is_some() => {
                    let ev = handle_list_verify_requests(&state, peer_id.unwrap());
                    if let Some(b) = encode_event(&ev) {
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
            // привязанный аккаунт тоже получает уровень 2 (аккаунт = устройства)
            sync_bound_account_level(&mut st, pid, 2);
            flush_accounts(&mut st);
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
    // привязанный аккаунт пира получает тот же уровень (аккаунт = все устройства)
    sync_bound_account_level(&mut st, target, level);
    flush_accounts(&mut st);
    tracing::info!("relay: {} верифицировал {} как уровень {}", verifier, target, level);
    RelayEvent::VerificationResult {
        target,
        level,
        success: true,
        reason: None,
    }
}

// ─────────────── аккаунты ───────────────

/// Хеш пароля: argon2id (те же параметры, что client recovery.rs).
fn hash_password(pass: &str, salt: &[u8]) -> [u8; 32] {
    let params = Params::new(19_456, 2, 1, Some(32)).expect("параметры argon2");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon2
        .hash_password_into(pass.as_bytes(), salt, &mut out)
        .expect("argon2 hash");
    out
}

/// Сверка пароля: пересчёт хеша с сохранённой солью + constant-time сравнение
/// (детерминизм argon2id: те же параметры+соль+пароль -> тот же хеш).
fn check_password(pass: &str, salt: &[u8], expected: &[u8; 32]) -> bool {
    let params = Params::new(19_456, 2, 1, Some(32)).expect("параметры argon2");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    if argon2.hash_password_into(pass.as_bytes(), salt, &mut out).is_err() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in out.iter().zip(expected.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Реестр аккаунтов с диска (bincode). Fail-open: нет файла / мусор — пусто.
fn load_accounts(path: &std::path::Path) -> HashMap<String, Account> {
    match std::fs::read(path) {
        Ok(bytes) => bincode::deserialize::<HashMap<String, Account>>(&bytes).unwrap_or_default(),
        Err(_) => HashMap::new(),
    }
}

/// Сохранить реестр на диск атомарно (tmp + rename); ошибки — только лог.
fn save_accounts(path: &std::path::Path, accounts: &HashMap<String, Account>) {
    let Ok(bytes) = bincode::serialize(accounts) else {
        tracing::warn!("аккаунты: не удалось сериализовать");
        return;
    };
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, path)) {
        tracing::warn!("аккаунты: не удалось записать {}: {e}", path.display());
    }
}

/// Немедленный сейв аккаунтов, если есть изменения и файл настроен.
/// Периодический сейвер в main() — для истории (частые SyncPush), этот —
/// для значимых изменений (создание/ник/верификация), чтобы рестарт relay
/// не терял их.
fn flush_accounts(st: &mut State) {
    if !st.accounts_dirty {
        return;
    }
    if let Some(path) = &st.accounts_file {
        save_accounts(path, &st.accounts);
    }
    st.accounts_dirty = false;
}

/// Онбординг с диска (bincode). Fail-open: нет файла / мусор — пусто.
fn load_onboard(path: &std::path::Path) -> OnboardStore {
    match std::fs::read(path) {
        Ok(bytes) => bincode::deserialize::<OnboardStore>(&bytes).unwrap_or_default(),
        Err(_) => OnboardStore::default(),
    }
}

/// Сохранить онбординг на диск атомарно (tmp + rename); ошибки — только лог.
fn save_onboard(path: &std::path::Path, st: &State) {
    let store = OnboardStore {
        invites: st.invites.clone(),
        requests: st.verify_requests.clone(),
        next_req_id: st.next_req_id,
    };
    let Ok(bytes) = bincode::serialize(&store) else {
        tracing::warn!("онбординг: не удалось сериализовать");
        return;
    };
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, path)) {
        tracing::warn!("онбординг: не удалось записать {}: {e}", path.display());
    }
}

/// Немедленный сейв онбординга, если есть изменения и файл настроен
/// (коды/заявки редки — сейвим сразу, не ждём периодического сейвера).
fn flush_onboard(st: &mut State) {
    if !st.onboard_dirty {
        return;
    }
    if let Some(path) = &st.onboard_file {
        save_onboard(path, st);
    }
    st.onboard_dirty = false;
}

/// Отказ аккаунт-операции (имя/ник пустые, соль нулевая).
fn account_fail(reason: &str) -> RelayEvent {
    RelayEvent::AccountResult {
        ok: false,
        name: String::new(),
        nickname: String::new(),
        level: 0,
        salt: [0u8; 16],
        reason: Some(reason.to_string()),
    }
}

/// Успех аккаунт-операции: соль возвращается клиенту (вывод ключа истории
/// на новых устройствах должен дать тот же ключ).
fn account_result(a: &Account) -> RelayEvent {
    RelayEvent::AccountResult {
        ok: true,
        name: a.name.clone(),
        nickname: a.nickname.clone(),
        level: a.level,
        salt: a.pass_salt,
        reason: None,
    }
}

/// Гейт записи: Chat/Delete пропускаем пирам с уровнем ≥2 (верифицированные)
/// или с привязанным аккаунтом уровнем ≥1. Вызов — только для wire-кадров.
fn wire_gate_ok(state: &Arc<Mutex<State>>, pid: PeerId) -> bool {
    let st = state.lock().unwrap();
    if st.verification_levels.get(&pid).copied().unwrap_or(0) >= 2 {
        return true;
    }
    match st.peer_account.get(&pid) {
        Some(name) => st
            .accounts
            .get(name)
            .is_some_and(|a| a.level >= 1),
        None => false,
    }
}

/// Создать аккаунт: имя 3..32 без пробелов (уникальность без учёта регистра),
/// пароль 6..128; соль 16 байт, argon2id-хеш. Привязка peer_id -> аккаунт.
/// Новый аккаунт не верифицирован (уровень 0) — писать нельзя, пока основатель
/// не выдаст уровень ≥1. Успех: AccountResult с солью; сейв немедленный.
fn handle_create_account(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    name: &str,
    pass: &str,
) -> RelayEvent {
    let name = name.trim();
    let n_len = name.chars().count();
    if n_len < NAME_MIN || n_len > NAME_MAX || name.chars().any(char::is_whitespace) {
        return account_fail("имя: 3..32 символа, без пробелов");
    }
    if pass.chars().count() < PASS_MIN || pass.chars().count() > PASS_MAX {
        return account_fail("пароль: 6..128 символов");
    }
    let key = name.to_lowercase();
    let mut st = state.lock().unwrap();
    if st.accounts.contains_key(&key) {
        return account_fail("имя уже занято");
    }
    let mut salt = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut salt);
    let account = Account {
        name: name.to_string(),
        pass_salt: salt,
        pass_hash: hash_password(pass, &salt),
        nickname: name.to_string(),
        level: 0,
        created: now_secs(),
        seq: 1,
        items: Vec::new(),
    };
    st.accounts.insert(key.clone(), account.clone());
    st.peer_account.insert(pid, key);
    st.accounts_dirty = true;
    flush_accounts(&mut st);
    tracing::info!("relay: аккаунт создан {} ({})", account.name, pid);
    account_result(&account)
}

/// Войти в аккаунт: argon2id-сверка, привязка peer_id (один аккаунт — много
/// устройств: несколько peer_id могут быть привязаны к одному имени).
/// Успех: AccountResult — соль возвращается, новый клиент выводит тот же ключ
/// истории. Пароль не логируется.
fn handle_login_account(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    name: &str,
    pass: &str,
) -> RelayEvent {
    let key = name.trim().to_lowercase();
    let mut st = state.lock().unwrap();
    let Some(account) = st.accounts.get(&key).cloned() else {
        return account_fail("аккаунт не найден");
    };
    if !check_password(pass, &account.pass_salt, &account.pass_hash) {
        tracing::warn!("relay: неверный пароль аккаунта {} от {}", key, pid);
        return account_fail("неверный пароль");
    }
    st.peer_account.insert(pid, key);
    tracing::info!("relay: вход в аккаунт {} ({})", account.name, pid);
    account_result(&account)
}

/// Сменить ник привязанного аккаунта: отправителю — AccountResult, другим
/// онлайн-устройствам аккаунта — AccountEvent (ник синхронизируется везде).
fn handle_set_nickname(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    nickname: &str,
) -> RelayEvent {
    let nickname = nickname.trim();
    if nickname.is_empty()
        || nickname.chars().count() > NICK_MAX
        || nickname.contains(['\n', '\r'])
    {
        return account_fail("ник: 1..32 символа, без переводов строки");
    }
    let mut st = state.lock().unwrap();
    let Some(name) = st.peer_account.get(&pid).cloned() else {
        return account_fail("нет привязанного аккаунта");
    };
    // другие онлайн-устройства аккаунта (собираем до мутации — короче с борроу)
    let others: Vec<PeerId> = st
        .online
        .iter()
        .filter(|(p, _)| **p != pid)
        .filter(|(p, _)| st.peer_account.get(*p) == Some(&name))
        .map(|(p, _)| *p)
        .collect();
    let event: RelayEvent;
    match st.accounts.get_mut(&name) {
        Some(account) => {
            account.nickname = nickname.to_string();
            event = account_result(account);
        }
        None => return account_fail("аккаунт не найден"),
    }
    st.accounts_dirty = true;
    flush_accounts(&mut st);
    let (name_orig, level) = st
        .accounts
        .get(&name)
        .map(|a| (a.name.clone(), a.level))
        .unwrap_or_default();
    for p in others {
        if let Some(c) = st.online.get(&p) {
            if let Some(b) = encode_event(&RelayEvent::AccountEvent {
                name: name_orig.clone(),
                nickname: nickname.to_string(),
                level,
            }) {
                let _ = c.tx.send(b);
            }
        }
    }
    tracing::info!("relay: аккаунт {} сменил ник ({})", name_orig, pid);
    event
}

/// Верифицировать аккаунт по имени: verifier уровень ≥2; уровень 2 — только
/// основатель; выше своего уровня нельзя. Обновляет account.level и уровни
/// верификации всех привязанных пиров (+ оба файла), онлайн-устройствам
/// аккаунта шлёт MyVerification + AccountEvent. Ответ — AccountResult.
fn handle_verify_account(
    state: &Arc<Mutex<State>>,
    verifier: PeerId,
    name: &str,
    level: u8,
) -> RelayEvent {
    if level == 0 || level > 2 {
        return account_fail("уровень должен быть 1 или 2");
    }
    let key = name.trim().to_lowercase();
    let mut st = state.lock().unwrap();
    let verifier_level = st.verification_levels.get(&verifier).copied().unwrap_or(0);
    if verifier_level < 2 {
        return account_fail("недостаточно прав для верификации");
    }
    if level == 2 && !st.founders.contains_key(&verifier) {
        return account_fail("только основатель может назначить уровень 2");
    }
    if level > verifier_level {
        return account_fail("нельзя назначить уровень выше своего");
    }
    if !st.accounts.contains_key(&key) {
        return account_fail("аккаунт не найден");
    }
    st.accounts.get_mut(&key).unwrap().level = level;
    st.accounts_dirty = true;
    flush_accounts(&mut st);
    // Заявки на верификацию этого аккаунта — пометить одобренными.
    let mut resolved_any = false;
    for r in st.verify_requests.iter_mut() {
        if r.account == key && !r.resolved {
            r.resolved = true;
            resolved_any = true;
        }
    }
    if resolved_any {
        st.onboard_dirty = true;
        flush_onboard(&mut st);
    }
    let bound: Vec<PeerId> = st
        .peer_account
        .iter()
        .filter(|(_, n)| **n == key)
        .map(|(p, _)| *p)
        .collect();
    let (name_orig, nickname) = st
        .accounts
        .get(&key)
        .map(|a| (a.name.clone(), a.nickname.clone()))
        .unwrap_or_default();
    for p in &bound {
        st.verification_levels.insert(*p, level);
        if let Some(c) = st.online.get(p) {
            if let Some(b) = encode_event(&RelayEvent::MyVerification { level }) {
                let _ = c.tx.send(b);
            }
            if let Some(b) = encode_event(&RelayEvent::AccountEvent {
                name: name_orig.clone(),
                nickname: nickname.clone(),
                level,
            }) {
                let _ = c.tx.send(b);
            }
        }
    }
    if let Some(path) = &st.verification_file {
        save_verification_levels(path, &st.verification_levels);
    }
    tracing::info!("relay: {} верифицировал аккаунт {} как уровень {}", verifier, name_orig, level);
    RelayEvent::AccountResult {
        ok: true,
        name: name_orig,
        nickname,
        level,
        salt: [0u8; 16],
        reason: None,
    }
}

// ─────────────── онбординг: хендлеры ───────────────

/// Сгенерировать код-приглашение: INVITE_CODE_LEN символов из алфавита без
/// неоднозначных (нет 0/O/1/I). Коллизии — редкие, перебираем.
fn gen_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::with_capacity(INVITE_CODE_LEN);
    for _ in 0..INVITE_CODE_LEN {
        let mut b = [0u8; 1];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
        out.push(ALPHABET[(b[0] as usize) % ALPHABET.len()] as char);
    }
    out
}

/// Сгенерировать одноразовый код-приглашение. Отправитель — привязанный
/// аккаунт уровнем ≥1 (верифицированный). Ответ — InviteIssued { code }.
fn handle_issue_invite(state: &Arc<Mutex<State>>, pid: PeerId) -> RelayEvent {
    let mut st = state.lock().unwrap();
    let Some(name) = st.peer_account.get(&pid).cloned() else {
        return RelayEvent::InviteIssued { code: String::new(), reason: Some("нужен аккаунт".into()) };
    };
    let Some(account) = st.accounts.get(&name) else {
        return RelayEvent::InviteIssued { code: String::new(), reason: Some("аккаунт не найден".into()) };
    };
    if account.level < 1 {
        return RelayEvent::InviteIssued {
            code: String::new(),
            reason: Some("коды-приглашения выдаёт только верифицированный аккаунт".into()),
        };
    }
    loop {
        let code = gen_code();
        if !st.invites.contains_key(&code) {
            st.invites.insert(
                code.clone(),
                InviteRec { issuer: name.clone(), created: now_secs() },
            );
            st.onboard_dirty = true;
            flush_onboard(&mut st);
            tracing::info!("relay: код-приглашение выдан аккаунту {} ({})", name, pid);
            return RelayEvent::InviteIssued { code, reason: None };
        }
    }
}

/// Активировать код-приглашение: код гасится (одноразовый), аккаунту
/// заявителя — уровень 1 (+ уровни всех его привязанных пиров, сейв обоих
/// файлов). Онлайн-устройствам аккаунта — MyVerification + AccountEvent.
fn handle_redeem_invite(state: &Arc<Mutex<State>>, pid: PeerId, code: &str) -> RelayEvent {
    let code = code.trim().to_uppercase();
    if code.is_empty() || code.len() != INVITE_CODE_LEN {
        return RelayEvent::InviteRedeemed { ok: false, reason: Some("код: 8 символов".into()) };
    }
    let mut st = state.lock().unwrap();
    let Some(name) = st.peer_account.get(&pid).cloned() else {
        return RelayEvent::InviteRedeemed { ok: false, reason: Some("нужен аккаунт".into()) };
    };
    if !st.invites.contains_key(&code) {
        return RelayEvent::InviteRedeemed { ok: false, reason: Some("код не найден или уже использован".into()) };
    }
    let Some(account) = st.accounts.get_mut(&name) else {
        return RelayEvent::InviteRedeemed { ok: false, reason: Some("аккаунт не найден".into()) };
    };
    if account.level >= 1 {
        st.invites.remove(&code);
        st.onboard_dirty = true;
        flush_onboard(&mut st);
        return RelayEvent::InviteRedeemed { ok: false, reason: Some("аккаунт уже верифицирован".into()) };
    }
    st.invites.remove(&code); // одноразовый — гасим
    st.onboard_dirty = true;
    let level = 1;
    {
        let account = st.accounts.get_mut(&name).unwrap();
        account.level = level;
    }
    st.accounts_dirty = true;
    flush_accounts(&mut st);
    let bound: Vec<PeerId> = st
        .peer_account
        .iter()
        .filter(|(_, n)| **n == name)
        .map(|(p, _)| *p)
        .collect();
    let (name_orig, nickname) = st
        .accounts
        .get(&name)
        .map(|a| (a.name.clone(), a.nickname.clone()))
        .unwrap_or_default();
    for p in &bound {
        st.verification_levels.insert(*p, level);
        if let Some(c) = st.online.get(p) {
            if let Some(b) = encode_event(&RelayEvent::MyVerification { level }) {
                let _ = c.tx.send(b);
            }
            if let Some(b) = encode_event(&RelayEvent::AccountEvent {
                name: name_orig.clone(),
                nickname: nickname.clone(),
                level,
            }) {
                let _ = c.tx.send(b);
            }
        }
    }
    if let Some(path) = &st.verification_file {
        save_verification_levels(path, &st.verification_levels);
    }
    st.onboard_dirty = true;
    flush_onboard(&mut st);
    tracing::info!("relay: код-приглашение активирован аккаунтом {} ({})", name, pid);
    RelayEvent::InviteRedeemed { ok: true, reason: None }
}

/// Заявка основателю на верификацию (имя/фамилия/телефон/email).
/// Привязанный аккаунт заявителя обязателен; pending-дубликаты по аккаунту
/// заменяются новой заявкой (anti-spam). Основателям онлайн — пуш списка.
fn handle_request_verification(
    state: &Arc<Mutex<State>>,
    pid: PeerId,
    name: &str,
    surname: &str,
    phone: &str,
    email: &str,
) -> RelayEvent {
    fn bad(s: &str, max: usize) -> bool {
        s.trim().is_empty() || s.chars().count() > max || s.contains(['\n', '\r'])
    }
    if bad(name, 64) || bad(surname, 64) || bad(phone, 32) || bad(email, 128) {
        return RelayEvent::VerifyRequestResult { ok: false, reason: Some("заполните все поля (имя/фамилия ≤64, телефон ≤32, email ≤128, без переводов строки)".into()) };
    }
    let mut st = state.lock().unwrap();
    let Some(account) = st.peer_account.get(&pid).cloned() else {
        return RelayEvent::VerifyRequestResult { ok: false, reason: Some("нужен аккаунт".into()) };
    };
    if !st.accounts.contains_key(&account) {
        return RelayEvent::VerifyRequestResult { ok: false, reason: Some("аккаунт не найден".into()) };
    }
    if st.accounts.get(&account).map(|a| a.level >= 1).unwrap_or(false) {
        return RelayEvent::VerifyRequestResult { ok: false, reason: Some("аккаунт уже верифицирован".into()) };
    }
    // pending-дубликат: заменяем старую заявку того же аккаунта.
    st.verify_requests.retain(|r| !(r.account == account && !r.resolved));
    let req = VerifyRequest {
        id: st.next_req_id,
        account: account.clone(),
        peer_id: pid,
        name: name.trim().to_string(),
        surname: surname.trim().to_string(),
        phone: phone.trim().to_string(),
        email: email.trim().to_string(),
        ts: now_secs(),
        resolved: false,
    };
    st.next_req_id += 1;
    st.verify_requests.push(req);
    let req_id = st.next_req_id - 1;
    // Вытеснение старых (резолвнутых в первую очередь).
    while st.verify_requests.len() > REQ_MAX_ITEMS {
        let idx = st
            .verify_requests
            .iter()
            .position(|r| r.resolved)
            .or(Some(0));
        match idx {
            Some(i) => {
                st.verify_requests.remove(i);
            }
            None => break,
        }
    }
    st.onboard_dirty = true;
    flush_onboard(&mut st);
    // Пуш списка заявок всем онлайн-основателям.
    let items: Vec<VerifyRequest> = st
        .verify_requests
        .iter()
        .filter(|r| !r.resolved)
        .cloned()
        .collect();
    for (fp, _) in st.founders.iter() {
        if let Some(c) = st.online.get(fp) {
            if let Some(b) = encode_event(&RelayEvent::VerifyRequests { items: items.clone() }) {
                let _ = c.tx.send(b);
            }
        }
    }
    tracing::info!("relay: заявка на верификацию #{} от аккаунта {} ({})", req_id, account, pid);
    RelayEvent::VerifyRequestResult { ok: true, reason: None }
}

/// Список заявок на верификацию (только основатель: peer в реестре founders).
fn handle_list_verify_requests(state: &Arc<Mutex<State>>, pid: PeerId) -> RelayEvent {
    let st = state.lock().unwrap();
    if !st.founders.contains_key(&pid) {
        return RelayEvent::VerifyRequests { items: Vec::new() };
    }
    let items: Vec<VerifyRequest> = st
        .verify_requests
        .iter()
        .filter(|r| !r.resolved)
        .cloned()
        .collect();
    RelayEvent::VerifyRequests { items }
}

/// Пуш E2EE-истории: seq/ts назначает сервер; пустые и oversized ct скипаются;
/// вытеснение старых при SYNC_MAX_ITEMS/SYNC_MAX_BYTES; только флаг dirty
/// (периодический сейвер). Не привязанный пир — молчаливый дроп, без ответа.
/// Новые записи сразу фан-аутятся другим онлайн-устройствам аккаунта
/// (SyncPushed) — иначе устройство, онлайн в момент отправки, не увидит
/// сообщение до следующего логина (SyncFetch).
fn handle_sync_push(state: &Arc<Mutex<State>>, pid: PeerId, items: Vec<Vec<u8>>) {
    if items.is_empty() {
        return;
    }
    let mut st = state.lock().unwrap();
    let Some(name) = st.peer_account.get(&pid).cloned() else {
        tracing::debug!("relay: SyncPush от {} без аккаунта — дроп", pid);
        return;
    };
    let Some(account) = st.accounts.get_mut(&name) else {
        return;
    };
    let now = now_secs();
    let mut fresh: Vec<SyncItem> = Vec::new();
    for ct in items {
        if ct.is_empty() || ct.len() > mc_protocol::MAX_FRAME_LEN {
            continue;
        }
        let seq = account.seq;
        account.seq = seq.saturating_add(1);
        let item = SyncItem { seq, ts: now, ct };
        account.items.push(item.clone());
        fresh.push(item);
    }
    let mut bytes: usize = account.items.iter().map(|i| i.ct.len()).sum();
    while account.items.len() > SYNC_MAX_ITEMS || bytes > SYNC_MAX_BYTES {
        let Some(front) = account.items.first() else {
            break;
        };
        bytes = bytes.saturating_sub(front.ct.len());
        account.items.remove(0);
    }
    st.accounts_dirty = true;
    // Фан-аут другим онлайн-устройствам аккаунта (паттерн handle_set_nickname).
    if !fresh.is_empty() {
        let others: Vec<PeerId> = st
            .online
            .iter()
            .filter(|(p, _)| **p != pid)
            .filter(|(p, _)| st.peer_account.get(*p) == Some(&name))
            .map(|(p, _)| *p)
            .collect();
        for p in others {
            if let Some(c) = st.online.get(&p) {
                if let Some(b) = encode_event(&RelayEvent::SyncPushed {
                    items: fresh.clone(),
                }) {
                    let _ = c.tx.send(b);
                }
            }
        }
    }
}

/// Выбрать историю после курсора (страница: SYNC_PAGE_ITEMS записей /
/// SYNC_PAGE_BYTES байт, но минимум одна запись — огромный ct не застревает).
/// Пагинация: клиент повторяет SyncFetch{after_seq: last_seq}, пока страница
/// не пуста. Не привязанный пир — пустой ответ.
fn handle_sync_fetch(state: &Arc<Mutex<State>>, pid: PeerId, after_seq: u64) -> Vec<SyncItem> {
    let st = state.lock().unwrap();
    let Some(name) = st.peer_account.get(&pid) else {
        return Vec::new();
    };
    let Some(account) = st.accounts.get(name) else {
        return Vec::new();
    };
    let mut out: Vec<SyncItem> = Vec::new();
    let mut bytes = 0usize;
    for item in account.items.iter().skip_while(|i| i.seq <= after_seq) {
        // первая запись всегда входит (иначе ct > SYNC_PAGE_BYTES
        // навсегда застрял бы за курсором)
        if !out.is_empty()
            && (out.len() >= SYNC_PAGE_ITEMS || bytes + item.ct.len() > SYNC_PAGE_BYTES)
        {
            break;
        }
        bytes += item.ct.len();
        out.push(item.clone());
    }
    out
}

/// Синхронизировать уровень привязанного аккаунта: пир получил уровень
/// (основатель/верификация) — его аккаунт получает не меньше (аккаунт = все
/// устройства; уровень пира и аккаунта не должны разъезжаться).
fn sync_bound_account_level(st: &mut State, pid: PeerId, level: u8) {
    if let Some(name) = st.peer_account.get(&pid).cloned() {
        if let Some(account) = st.accounts.get_mut(&name) {
            if account.level < level {
                account.level = level;
                st.accounts_dirty = true;
            }
        }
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