//! meshcall voice — P2P голос: LAN discovery или DHT -> QUIC -> Opus mesh.
//!
//! По умолчанию запускается GUI (iced): список пиров, чат, микрофон-тумблер.
//! `--cli` — headless режим (stdin/stdout), та же сеть под капотом.
//!
//! Запуск: два терминала в одной LAN:
//!   meshcall --name аля
//!   meshcall --name боря
//! Говори в микрофон — слышно на другом конце. В GUI — чат и тумблеры.
//!
//! Через интернет (фаза 2, DHT, ноль центральных серверов):
//!   A: meshcall --dht --bootstrap 1.2.3.4:4434
//!   B: meshcall --dht --bootstrap 1.2.3.4:4434 --connect <peer-id-A>
//! bootstrap.txt в config dir запоминает узлы между запусками.
//! --no-lan — только DHT (для тестов); --dht-port — свой порт (дефолт 4434).

use anyhow::{bail, Context, Result};
use cpal::Stream;
use mc_audio::{OpusDecoder, FRAME_SAMPLES};
use mc_net::{
    broadcast_discover, dial, discovery_listener, gen_identity, listen, DiscoveredPeer,
    IdentityCerts,
};
use mc_protocol::{decode, encode, ChatTag, FounderVouch, PeerId, Profile};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{govban, illicit, links, profanity};
use mc_protocol::Message as Wire; // GUI свой Message — не конфликтует
use quinn::{Connection, Endpoint};

mod recovery;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::BroadcastStream;

const DEFAULT_PORT: u16 = 4433;
const CHAT_HISTORY_MAX: usize = 300;
/// Старая массовая группа «Общий»: такие сообщения тихо дропаем — чата больше нет.
const LOBBY_GROUP: &str = "lobby";
/// Уникальный id каждого сообщения — дедуп при рассылке.
static MSG_ID: AtomicU64 = AtomicU64::new(1);

// ─────────────── события mesh -> UI/CLI ───────────────

#[derive(Clone, Debug)]
enum MeshEvent {
    Chat { from: PeerId, chat: ChatTag, text: String, id: u64 },
    /// Пир удалил своё сообщение (первая минута) — выкинуть копию.
    Deleted { from: PeerId, chat: ChatTag, id: u64 },
    /// Пир — основатель: валидный vouche пришёл в Hello.
    FounderVouch { peer_id: PeerId },
    PeerJoined {
        peer_id: PeerId,
        name: String,
        profile: Option<Profile>,
    },
    /// Пир сменил имя/профиль (повторный hello) — обновляем в списке.
    PeerRenamed {
        peer_id: PeerId,
        name: String,
        profile: Option<Profile>,
    },
    PeerLeft { peer_id: PeerId },
    Voice { from: PeerId },
    MicLevel(f32),
    /// Входящий звонок (Ring): рингтон + UI «Ответить/Отклонить».
    Ring { from: PeerId },
    /// Звонок принят (RingAck): обе стороны в режиме звонка.
    RingAck { from: PeerId },
    /// Звонок закончен/отклонён (RingEnd или пир отключился).
    RingEnd { from: PeerId },
}

static EVENTS: OnceLock<broadcast::Sender<MeshEvent>> = OnceLock::new();

fn emit(ev: MeshEvent) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(ev);
    }
}

fn short_id(id: PeerId) -> String {
    id.to_hex()[..8].to_string()
}

// ─────────────── общее состояние mesh (шарится между задачами и GUI) ───────────────

/// Держит аудио-стримы живыми (важно: дропнутый cpal::Stream убивает захват!)
/// и умеет менять устройство на летку (respawn стрима).
/// `out_tx` шарится с Mesh — при смене динамиков канал заменяется, ридеры
/// продолжают слать в актуальный sender.
#[derive(Clone)]
struct AudioCtl {
    capture: Arc<Mutex<Option<Stream>>>,
    output: Arc<Mutex<Option<Stream>>>,
    mic_device: Arc<Mutex<Option<String>>>,
    spk_device: Arc<Mutex<Option<String>>>,
    pkt_tx: mpsc::Sender<Vec<u8>>,
    out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    mute: Arc<AtomicBool>,
    level_tx: mpsc::Sender<f32>,
}

impl AudioCtl {
    fn new(
        capture: Stream,
        output: Stream,
        mic_device: Option<String>,
        spk_device: Option<String>,
        pkt_tx: mpsc::Sender<Vec<u8>>,
        out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
        mute: Arc<AtomicBool>,
        level_tx: mpsc::Sender<f32>,
    ) -> Self {
        Self {
            capture: Arc::new(Mutex::new(Some(capture))),
            output: Arc::new(Mutex::new(Some(output))),
            mic_device: Arc::new(Mutex::new(mic_device)),
            spk_device: Arc::new(Mutex::new(spk_device)),
            pkt_tx,
            out_tx,
            mute,
            level_tx,
        }
    }

    /// Сменить микрофон: старый стрим дропается ПЕРЕД открытием нового
    /// (гарнитура = одно устройство, иначе busy). При ошибке фолбэк на
    /// дефолт. Возвращает имя фактически используемого устройства.
    fn set_mic_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.capture.lock().unwrap().take()); // освобождаем устройство
        let stream = match mc_audio::spawn_capture_with_device(
            self.pkt_tx.clone(),
            self.mute.clone(),
            Some(self.level_tx.clone()),
            name.clone(),
        ) {
            Ok(s) => (s, name.clone()),
            Err(e) => {
                tracing::warn!("микрофон '{:?}' не открылся ({e}) — фолбэк на дефолт", name);
                let s = mc_audio::spawn_capture(
                    self.pkt_tx.clone(),
                    self.mute.clone(),
                    Some(self.level_tx.clone()),
                )
                .context("захват (фолбэк)")?;
                (s, mc_audio::input_device_name())
            }
        };
        let (stream, effective) = stream;
        *self.mic_device.lock().unwrap() = effective.clone();
        *self.capture.lock().unwrap() = Some(stream);
        save_device("mic.txt", effective.as_deref());
        Ok(effective)
    }

    /// Сменить динамики: старый стрим дропается ПЕРЕД открытием нового
    /// (иначе PipeWire ругается "device temporarily busy"). При ошибке
    /// фолбэк на дефолтное устройство — звук не умирает. Возвращает имя
    /// фактически используемого устройства (для синхронизации UI).
    fn set_spk_device(&self, name: Option<String>) -> Result<Option<String>> {
        drop(self.output.lock().unwrap().take()); // освобождаем устройство
        let (tx, rx) = mpsc::channel::<Vec<f32>>(64);
        let (stream, tx, effective) = match mc_audio::spawn_output_with_device(rx, name.clone()) {
            Ok(s) => (s, tx, name.clone()),
            Err(e) => {
                tracing::warn!("динамики '{:?}' не открылись ({e}) — фолбэк на дефолт", name);
                let (tx2, rx2) = mpsc::channel::<Vec<f32>>(64);
                let s = mc_audio::spawn_output_with_device(rx2, None)
                    .context("воспроизведение (фолбэк)")?;
                (s, tx2, mc_audio::output_device_name())
            }
        };
        *self.out_tx.lock().unwrap() = tx;
        *self.spk_device.lock().unwrap() = effective.clone();
        *self.output.lock().unwrap() = Some(stream);
        save_device("spk.txt", effective.as_deref());
        Ok(effective)
    }
}

// ─────────────── сохранённый выбор устройств ───────────────

fn read_saved_device(file: &str) -> Option<String> {
    let path = config_dir().ok()?.join(file);
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn save_device(file: &str, name: Option<&str>) {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(file), name.unwrap_or(""));
    }
}

/// Публичный профиль из config dir (first.txt / last.txt / phone.txt).
/// None, если все три пусты — тогда в Hello профиль не ходит.
fn load_profile() -> Option<Profile> {
    let first = read_saved_device("first.txt");
    let last = read_saved_device("last.txt");
    let phone = read_saved_device("phone.txt");
    if first.is_none() && last.is_none() && phone.is_none() {
        return None;
    }
    Some(Profile {
        first: first.unwrap_or_default(),
        last: last.unwrap_or_default(),
        phone: phone.unwrap_or_default(),
    })
}

#[derive(Clone)]
struct Mesh {
    /// peer -> соединения (может быть несколько: inbound + outbound)
    conns: Arc<Mutex<HashMap<PeerId, Vec<Arc<Connection>>>>>,
    /// addr -> peer (быстрая привязка входящих)
    addr_peer: Arc<Mutex<HashMap<SocketAddr, PeerId>>>,
    /// уже поздоровались: один PeerJoined на пир, сбрасывается при PeerLeft
    greeted: Arc<Mutex<HashSet<PeerId>>>,
    /// динамики: sender для декодированных семплов (меняется при смене устройства)
    out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    mute: Arc<AtomicBool>,
    my_id: PeerId,
    /// Имя шарится по Arc<Mutex>: GUI может менять его на лету,
    /// все Hello-сообщения читают актуальное значение.
    my_name: Arc<Mutex<String>>,
    audio: AudioCtl,
    /// Ключ основателя (creator.key): если есть — мы основатель и выдаём vouche.
    creator: Option<Arc<IdentityKey>>,
    /// Выданный нам vouche (если основатель пометил нас) — живёт в vouch.key.
    vouch: Arc<Mutex<Option<FounderVouch>>>,
    /// Дедуп чата: peer -> уже виденные id сообщений.
    seen_msgs: Arc<Mutex<HashMap<PeerId, HashSet<u64>>>>,
    /// QUIC endpoint (клон): ручные dial-ы по ссылке-приглашению.
    endpoint: Endpoint,
    /// Мой CA-сертификат (hex): вшиваем в ссылки-приглашения — пинит пира.
    cert_hex: String,
    /// Публичный профиль (имя/фамилия/телефон): GUI может менять на лету,
    /// все Hello читают актуальное значение.
    profile: Arc<Mutex<Option<Profile>>>,
    /// Активный голосовой звонок (пир): голос сценится на него. None —
    /// общего «комнаты» (голос всем). Ставится при Ring/RingAck.
    call: Arc<Mutex<Option<PeerId>>>,
    /// Входящий звонок: рингтон играет (пока здесь Some), ждём Ответить/Отклонить.
    incoming: Arc<Mutex<Option<PeerId>>>,
    // ── для DHT на лету (кнопка «Включить DHT» в настройках) ──
    identity_key: IdentityKey,
    ca_cert_der: Vec<u8>,
    quic_port: u16,
    dht_port: u16,
    /// Клин found_tx: живёт в.Mesh, чтобы found_rx диалера не умирал.
    dht_found_tx: mpsc::Sender<DiscoveredPeer>,
}

impl Mesh {
    /// Отправить сообщение чата; возвращает wire-id (для удаления/дедупа).
    fn send_chat(&self, chat: &ChatTag, text: &str) -> u64 {
        let id = MSG_ID.fetch_add(1, Ordering::Relaxed);
        let msg = encode(&Wire::Chat {
            from: self.my_id,
            chat: chat.clone(),
            text: text.to_string(),
            id,
        });
        let bytes = bytes::Bytes::from(msg);
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
        id
    }

    /// Удалить своё сообщение: всем пирам, чтобы исчезло у всех.
    fn send_delete(&self, chat: &ChatTag, id: u64) {
        let msg = encode(&Wire::Delete {
            from: self.my_id,
            chat: chat.clone(),
            id,
        });
        let bytes = bytes::Bytes::from(msg);
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
    }

    /// Отправить сообщение одному пиру (звонок: Ring/RingAck/RingEnd).
    /// false — пир оффлайн (соединений нет).
    fn send_call_msg(&self, peer: PeerId, msg: &Wire) -> bool {
        let conns = self.conns.lock().unwrap();
        let list = match conns.get(&peer) {
            Some(l) => l,
            None => return false,
        };
        let bytes = bytes::Bytes::from(encode(msg));
        for conn in list {
            let _ = conn.send_datagram(bytes.clone());
        }
        true
    }

    /// Позвонить пиру (Ring).
    fn send_ring(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::Ring { from: self.my_id })
    }

    /// Ответить на звонок (RingAck).
    fn send_ring_ack(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::RingAck { from: self.my_id })
    }

    /// Завершить/отклонить звонок (RingEnd).
    fn send_ring_end(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::RingEnd { from: self.my_id })
    }

    /// Выдать vouche конкретному пиру (только если мы основатель).
    fn send_vouch(&self, target: PeerId) -> bool {
        let creator = match &self.creator {
            Some(c) => c.clone(),
            None => return false,
        };
        let msg = encode(&Wire::Vouch {
            v: FounderVouch::sign(&creator, target),
        });
        let conns = self.conns.lock().unwrap();
        if let Some(list) = conns.get(&target) {
            for conn in list {
                let _ = conn.send_datagram(bytes::Bytes::from(msg.clone()));
            }
            return true;
        }
        false
    }

    /// Hello: свой vouche, если нас пометил основатель; иначе свой creator-подпись.
    fn hello_bytes(&self) -> Vec<u8> {
        let founder = match &self.creator {
            Some(c) => Some(FounderVouch::sign(c, self.my_id)),
            None => self.vouch.lock().unwrap().clone(),
        };
        encode(&Wire::Hello {
            peer_id: self.my_id,
            display_name: self.my_name.lock().unwrap().clone(),
            founder,
            profile: self.profile.lock().unwrap().clone(),
        })
    }

    /// Включить DHT на лету (кнопка в настройках / --dht / dht_on.txt).
    /// Найденные пиры — тот же found_tx -> dial через QUIC с CA пира.
    fn spawn_dht(&self, bootstraps: Vec<SocketAddr>, connect: Vec<PeerId>) {
        let opts = mc_net::dht::DhtOptions {
            my_id: self.my_id,
            identity_key: self.identity_key.clone(),
            quic_port: self.quic_port,
            ca_cert_der: self.ca_cert_der.clone(),
            dht_port: self.dht_port,
            bootstrap: bootstraps,
            connect,
            found_tx: self.dht_found_tx.clone(),
        };
        tokio::spawn(async move {
            match mc_net::dht::DhtNode::new(opts).await {
                Ok(node) => {
                    if let Err(e) = node.run().await {
                        tracing::error!("dht: {e}");
                    }
                }
                Err(e) => tracing::error!("dht: {e}"),
            }
        });
    }

    /// Разослать свежий Hello всем текущим соединениям (после создания creator.key).
    fn resend_hellos(&self) {
        let bytes = bytes::Bytes::from(self.hello_bytes());
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
    }
}

fn register_conn(mesh: &Mesh, peer_id: PeerId, conn: Arc<Connection>) {
    mesh.conns
        .lock()
        .unwrap()
        .entry(peer_id)
        .or_default()
        .push(conn);
}

/// Убрать соединение из списка пира; если все отвалились — PeerLeft.
fn drop_conn(mesh: &Mesh, peer_id: PeerId, conn: &Arc<Connection>) {
    let mut conns = mesh.conns.lock().unwrap();
    if let Some(list) = conns.get_mut(&peer_id) {
        list.retain(|c| !Arc::ptr_eq(c, conn));
        if list.is_empty() {
            conns.remove(&peer_id);
            mesh.greeted.lock().unwrap().remove(&peer_id);
            // Пир исчез — звонок/входящий ринг с ним закончились.
            let was_calling = {
                let mut call = mesh.call.lock().unwrap();
                let was = *call == Some(peer_id);
                if was {
                    *call = None;
                }
                was
            };
            let was_incoming = {
                let mut inc = mesh.incoming.lock().unwrap();
                let was = *inc == Some(peer_id);
                if was {
                    *inc = None;
                }
                was
            };
            if was_calling || was_incoming {
                emit(MeshEvent::RingEnd { from: peer_id });
            }
            emit(MeshEvent::PeerLeft { peer_id });
        }
    }
}

// ─────────────── идентичность / конфиг ───────────────

fn config_dir() -> Result<PathBuf> {
    // MESHCALL_CONFIG_DIR — для тестов нескольких инстансов на одной машине
    if let Some(dir) = std::env::var_os("MESHCALL_CONFIG_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .context("нет HOME/XDG_CONFIG_HOME")?;
    Ok(base.join("meshcall"))
}

/// Постоянная идентичность: ed25519-ключ (id.key) + peer.id (=sha256(pubkey))
/// + CA (ca.crt/ca.key) + leaf (node.crt/node.key).
///
/// Миграция с фазы 2 (случайный peer.id): если id.key нет — генерим новый ключ,
/// peer.id перезаписывается на sha256(pubkey). CA-сертификаты остаются (они не
/// привязаны к peer_id), перегенерируются только если отсутствуют.
fn load_identity() -> Result<(PeerId, IdentityCerts, IdentityKey)> {
    let dir = config_dir()?;
    let id_path = dir.join("peer.id");
    let id_key_path = dir.join("id.key");
    let ca_cert_path = dir.join("ca.crt");
    let ca_key_path = dir.join("ca.key");
    let node_cert_path = dir.join("node.crt");
    let node_key_path = dir.join("node.key");

    // ed25519-ключ: существующий или свежий (миграция/первый запуск).
    let identity_key = match std::fs::read(&id_key_path) {
        Ok(bytes) if bytes.len() == 32 => {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            IdentityKey::from_bytes(&arr)
        }
        _ => {
            let key = IdentityKey::generate();
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&id_key_path, key.to_bytes())
                .with_context(|| format!("запись {}", id_key_path.display()))?;
            key
        }
    };
    let id = identity_key.peer_id();
    // peer.id всегда синхронен с ключом (иначе ID и подпись разъехались бы).
    std::fs::write(&id_path, id.to_hex())?;

    if ca_cert_path.exists()
        && ca_key_path.exists()
        && node_cert_path.exists()
        && node_key_path.exists()
    {
        return Ok((
            id,
            IdentityCerts {
                ca_cert_der: std::fs::read(&ca_cert_path)?,
                ca_key_der: std::fs::read(&ca_key_path)?,
                leaf_cert_der: std::fs::read(&node_cert_path)?,
                leaf_key_der: std::fs::read(&node_key_path)?,
            },
            identity_key,
        ));
    }

    let certs = gen_identity()?;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&ca_cert_path, &certs.ca_cert_der)?;
    std::fs::write(&ca_key_path, &certs.ca_key_der)?;
    std::fs::write(&node_cert_path, &certs.leaf_cert_der)?;
    std::fs::write(&node_key_path, &certs.leaf_key_der)?;
    Ok((id, certs, identity_key))
}

/// Ключ основателя с диска (если создан) — None, пока «Создать ключ основателя» не нажато.
fn load_creator_key() -> Option<IdentityKey> {
    let bytes = std::fs::read(config_dir().ok()?.join("creator.key")).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&bytes);
    Some(IdentityKey::from_bytes(&arr))
}

/// Создать и сохранить creator.key — мы становимся основателем.
fn create_creator_key() -> Result<IdentityKey> {
    let dir = config_dir()?;
    let key = IdentityKey::generate();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("creator.key"), key.to_bytes())
        .with_context(|| "запись creator.key")?;
    Ok(key)
}

/// Выданный нам vouche с диска (vouch.key) — если основатель нас пометил.
fn load_vouch() -> Option<FounderVouch> {
    let bytes = std::fs::read(config_dir().ok()?.join("vouch.key")).ok()?;
    mc_protocol::frame_decode::<FounderVouch>(&bytes).ok()
}

/// Сохранить полученный vouche на диск — переживёт перезапуск.
fn save_vouch(v: &FounderVouch) {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("vouch.key"), mc_protocol::frame_encode(v));
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

/// Все файлы идентичности из config dir — для recovery-экспорта.
fn identity_files() -> Result<Vec<(String, Vec<u8>)>> {
    let dir = config_dir()?;
    let mut files = Vec::new();
    for name in ["peer.id", "id.key", "ca.crt", "ca.key", "node.crt", "node.key"] {
        files.push((name.to_string(), std::fs::read(dir.join(name))?));
    }
    // creator.key может отсутствовать (основатель не создан) — не ошибка.
    let creator_path = dir.join("creator.key");
    if creator_path.exists() {
        files.push(("creator.key".to_string(), std::fs::read(&creator_path)?));
    }
    Ok(files)
}

/// Записать файлы идентичности из recovery-кода (перезапись config dir).
fn write_identity_files(files: &[(String, Vec<u8>)]) -> Result<()> {
    let dir = config_dir()?;
    std::fs::create_dir_all(&dir)?;
    for (name, data) in files {
        std::fs::write(dir.join(name), data)
            .with_context(|| format!("запись {}", name))?;
    }
    Ok(())
}

/// Есть ли устройство с таким именем и нужной способностью (input/output).
fn device_available(name: &str, input: bool, output: bool) -> bool {
    mc_audio::list_devices()
        .iter()
        .any(|(dn, i, o)| dn == name && (input && *i || output && *o))
}

/// Bootstrap-узлы DHT: аргументы --bootstrap + сохранённые в bootstrap.txt.
/// Новые из CLI дописываются в файл — при следующих запусках повторять не надо.
fn load_bootstraps(cli: &[String]) -> Result<Vec<SocketAddr>> {
    let dir = config_dir()?;
    let path = dir.join("bootstrap.txt");
    let mut list: Vec<String> = std::fs::read_to_string(&path)
        .map(|s| {
            s.lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect()
        })
        .unwrap_or_default();
    if !cli.is_empty() {
        for b in cli {
            if !list.contains(b) {
                list.push(b.clone());
            }
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, list.join("\n") + "\n")?;
    }
    list.iter()
        .map(|s| {
            s.parse::<SocketAddr>()
                .with_context(|| format!("битый bootstrap в {}", path.display()))
        })
        .collect()
}

// ─────────────── аргументы ───────────────

struct Args {
    name: String,
    port: u16,
    discovery_port: u16,
    dht_enabled: bool,
    no_lan: bool,
    dht_port: u16,
    bootstraps_cli: Vec<String>,
    connect: Vec<PeerId>,
    cli: bool,
    mic: Option<String>,
    spk: Option<String>,
}

fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().collect();
    let explicit_name = args
        .iter()
        .position(|a| a == "--name")
        .and_then(|i| args.get(i + 1).cloned());
    // нет --name: берём сохранённое имя из config dir (GUI его туда пишет).
    // Имя под запретом фильтра не принимается ни от CLI, ни из файла.
    let name = match explicit_name {
        Some(n) => match name_blocked(&n) {
            Some(reason) => {
                eprintln!("имя «{n}» запрещено фильтром ({reason}) — использую сохранённое имя");
                read_saved_device("name.txt").unwrap_or_else(|| "anonymous".into())
            }
            None => {
                save_device("name.txt", Some(&n)); // CLI-имя тоже запоминается
                n
            }
        },
        None => {
            let saved = read_saved_device("name.txt").unwrap_or_else(|| "anonymous".into());
            match name_blocked(&saved) {
                Some(reason) => {
                    eprintln!(
                        "сохранённое имя «{saved}» запрещено фильтром ({reason}) — начинаю как anonymous"
                    );
                    "anonymous".into()
                }
                None => saved,
            }
        }
    };
    let port: u16 = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let discovery_port: u16 = args
        .iter()
        .position(|a| a == "--discovery-port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(mc_net::DISCOVERY_PORT);
    let dht_enabled = args.iter().any(|a| a == "--dht");
    let no_lan = args.iter().any(|a| a == "--no-lan");
    let dht_port: u16 = args
        .iter()
        .position(|a| a == "--dht-port")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|p| p.parse().ok())
        .unwrap_or(mc_net::dht::DHT_DEFAULT_PORT);
    let bootstraps_cli: Vec<String> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--bootstrap")
        .filter_map(|(i, _)| args.get(i + 1).cloned())
        .collect();
    let mut connect: Vec<PeerId> = Vec::new();
    for i in 0..args.len() {
        if args[i] == "--connect" {
            match args.get(i + 1) {
                Some(s) => match PeerId::from_hex(s) {
                    Some(id) => connect.push(id),
                    None => eprintln!("--connect: невалидный peer id: {s}"),
                },
                None => eprintln!("--connect: нужно значение (peer id hex)"),
            }
        }
    }
    let cli = args.iter().any(|a| a == "--cli");
    let mic = args
        .iter()
        .position(|a| a == "--mic")
        .and_then(|i| args.get(i + 1).cloned());
    let spk = args
        .iter()
        .position(|a| a == "--spk")
        .and_then(|i| args.get(i + 1).cloned());
    Args {
        name,
        port,
        discovery_port,
        dht_enabled,
        no_lan,
        dht_port,
        bootstraps_cli,
        connect,
        cli,
        mic,
        spk,
    }
}

// ─────────────── сеть: вся сетевая машина живёт здесь ───────────────

async fn setup(args: Args) -> Result<Mesh> {
    let (my_id, certs, identity_key) = load_identity()?;
    // в discovery передаётся CA-сертификат (якорь доверия), не leaf
    let cert_hex = hex_encode(&certs.ca_cert_der);
    tracing::info!("я: {} [{my_id}], QUIC-порт {}", args.name, args.port);

    let endpoint = listen(args.port, certs.leaf_cert_der.clone(), certs.leaf_key_der.clone())?;

    // события: один broadcast-канал на всё приложение (GUI + CLI)
    let (event_tx, _) = broadcast::channel::<MeshEvent>(64);
    EVENTS.set(event_tx).ok();

    // аудио: захват -> opus-пакеты; уровень микрофона -> события UI.
    // ВАЖНО: стримы держим в AudioCtl внутри Mesh — дропнутый cpal::Stream
    // убивает захват/воспроизведение (баг: локальные let в setup умирали).
    // Микрофон по дефолту ВЫКЛ: случайный эфир аудио недопустим, пользователь
    // включает сам; выбор запоминается в config dir.
    let mic_muted_default = read_saved_device("mic_mute.txt").map(|s| s != "0").unwrap_or(true);
    let mute = Arc::new(AtomicBool::new(mic_muted_default));
    let (pkt_tx, mut pkt_rx) = mpsc::channel::<Vec<u8>>(64);
    let (level_tx, mut level_rx) = mpsc::channel::<f32>(8);
    // устройство: --mic/--spk приоритетнее сохранённого в config dir
    let mic_req = args.mic.clone().or_else(|| read_saved_device("mic.txt"));
    let spk_req = args.spk.clone().or_else(|| read_saved_device("spk.txt"));
    if args.mic.is_some() {
        save_device("mic.txt", args.mic.as_deref());
    }
    if args.spk.is_some() {
        save_device("spk.txt", args.spk.as_deref());
    }
    // эффективное: запрошенное устройство, если оно сейчас доступно, иначе дефолт
    let mic_eff = mic_req
        .as_deref()
        .filter(|n| device_available(n, true, false))
        .map(|s| s.to_string());
    if mic_req.is_some() && mic_eff.is_none() {
        tracing::warn!("микрофон '{:?}' недоступен — дефолт", mic_req);
    }
    let spk_eff = spk_req
        .as_deref()
        .filter(|n| device_available(n, false, true))
        .map(|s| s.to_string());
    if spk_req.is_some() && spk_eff.is_none() {
        tracing::warn!("динамики '{:?}' недоступны — дефолт", spk_req);
    }
    let capture =
        mc_audio::spawn_capture_with_device(pkt_tx.clone(), mute.clone(), Some(level_tx.clone()), mic_eff.clone())
            .context("микрофон (захват)")?;
    let (out_tx, out_rx) = mpsc::channel::<Vec<f32>>(64);
    let output =
        mc_audio::spawn_output_with_device(out_rx, spk_eff.clone()).context("динамики (воспроизведение)")?;
    let out_tx = Arc::new(Mutex::new(out_tx));
    let audio = AudioCtl::new(
        capture,
        output,
        mic_eff,
        spk_eff,
        pkt_tx.clone(),
        out_tx.clone(),
        mute.clone(),
        level_tx.clone(),
    );

    // Канал найденных пиров: LAN-discovery и DHT пишут сюда, диалер читает.
    // Создаём ДО Mesh — mesh держит клин (dht_found_tx), чтобы канал жил вечно.
    let (found_tx, mut found_rx) = mpsc::channel::<DiscoveredPeer>(32);

    let mesh = Mesh {
        conns: Arc::new(Mutex::new(HashMap::new())),
        addr_peer: Arc::new(Mutex::new(HashMap::new())),
        greeted: Arc::new(Mutex::new(HashSet::new())),
        endpoint: endpoint.clone(),
        cert_hex: cert_hex.clone(),
        out_tx,
        mute,
        my_id,
        my_name: Arc::new(Mutex::new(args.name.clone())),
        audio,
        creator: load_creator_key().map(Arc::new),
        vouch: Arc::new(Mutex::new(load_vouch())),
        seen_msgs: Arc::new(Mutex::new(HashMap::new())),
        profile: Arc::new(Mutex::new(load_profile())),
        call: Arc::new(Mutex::new(None)),
        incoming: Arc::new(Mutex::new(None)),
        identity_key,
        ca_cert_der: certs.ca_cert_der.clone(),
        quic_port: args.port,
        dht_port: args.dht_port,
        dht_found_tx: found_tx.clone(),
    };

    // уровень микрофона -> события UI (throttled в capture до 10 Гц)
    tokio::spawn(async move {
        while let Some(level) = level_rx.recv().await {
            emit(MeshEvent::MicLevel(level));
        }
    });

    // LAN discovery: отвечает на DISCOVER, отдаёт найденных пиров (addr + cert)
    if !args.no_lan {
        let cert_hex_for_listener = cert_hex.clone();
        let found_tx_disc = found_tx.clone(); // клин до closure — DHT ниже тоже нужен
        tokio::spawn(async move {
            if let Err(e) =
                discovery_listener(my_id, args.port, &cert_hex_for_listener, args.discovery_port, found_tx_disc)
                    .await
            {
                tracing::error!("discovery listener: {e}");
            }
        });
    }

    // входящие QUIC-соединения: пир может позвонить нам — принимаем и читаем.
    // ВАЖНО: спавним ДО initial-дials — иначе dial к пиру, который сам же и есть
    // (или к себе при тестах), виснет вечно: acceptor ещё не работает.
    {
        let endpoint = endpoint.clone();
        let mesh_in = mesh.clone();
        tokio::spawn(async move {
            loop {
                let incoming = match endpoint.accept().await {
                    Some(i) => i,
                    None => break, // endpoint закрыт
                };
                match incoming.await {
                    Ok(conn) => {
                        tracing::info!("входящее соединение от {}", conn.remote_address());
                        let conn = Arc::new(conn);
                        let hello = mesh_in.hello_bytes();
                        let _ = conn.send_datagram(bytes::Bytes::from(hello));
                        spawn_reader(mesh_in.clone(), conn);
                    }
                    Err(e) => tracing::warn!("входящее соединение не удалось: {e}"),
                }
            }
        });
    }

    // DHT (фаза 2): обнаружение в интернет. Найденные пиры — тот же found_tx
    // -> dial через QUIC с CA пира как якорем доверия.
    // Включается на лету: --dht, донат dht_on.txt или кнопка в настройках.
    let dht_on = args.dht_enabled || read_saved_device("dht_on.txt").as_deref() == Some("1");
    if dht_on {
        let bootstraps = load_bootstraps(&args.bootstraps_cli)?;
        if bootstraps.is_empty() {
            tracing::warn!("dht: нет bootstrap-узлов — ждём входящие анонсы (--bootstrap host:port)");
        }
        mesh.spawn_dht(bootstraps, args.connect.clone());
    }

    // дIALER + voice relay: новые пиры -> dial; captured-пакеты -> всем
    {
        let endpoint = endpoint.clone();
        let mesh_d = mesh.clone();
        let cert_hex_for_dial = cert_hex.clone();
        tokio::spawn(async move {
            // дедуп пиров по peer id: один пир может прийти с двух адресов
            let mut seen: HashSet<PeerId> = HashSet::new();
            let initial = if args.no_lan {
                Vec::new()
            } else {
                broadcast_discover(&mesh_d.my_id, args.port, &cert_hex_for_dial, args.discovery_port)
                    .await
                    .unwrap_or_else(|e| {
                        tracing::warn!("discovery: {e} — ждём входящих пиров");
                        Vec::new()
                    })
            };
            tracing::debug!("discovery: на старте найдено {} пиров", initial.len());
            for peer in initial {
                try_dial(&mesh_d, &endpoint, &peer, &mut seen).await;
            }
            // периодический re-broadcast: решает гонку одновременного старта
            // (окно 800 мс может закрыться раньше, чем listener пира забиндится)
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            tick.tick().await; // пропустить мгновенный первый тик (initial уже сделал)
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        if !args.no_lan {
                            if let Ok(peers) = broadcast_discover(
                                &mesh_d.my_id,
                                args.port,
                                &cert_hex_for_dial,
                                args.discovery_port,
                            )
                            .await
                            {
                                for peer in peers {
                                    try_dial(&mesh_d, &endpoint, &peer, &mut seen).await;
                                }
                            }
                        }
                    }
                    res = found_rx.recv() => {
                        match res {
                            Some(peer) => try_dial(&mesh_d, &endpoint, &peer, &mut seen).await,
                            None => break, // все отправители найдены-пиров dropped — выходим
                        }
                    }
                    res = pkt_rx.recv() => {
                        match res {
                            Some(pkt) => {
                                let pkt_len = pkt.len();
                                let msg = encode(&Wire::VoiceFrame {
                                    from: mesh_d.my_id,
                                    seq: 0,
                                    payload: pkt,
                                });
                                let bytes = bytes::Bytes::from(msg);
                                // Звонок: голос только собеседнику; иначе — общая комната.
                                let call = *mesh_d.call.lock().unwrap();
                                if let Some(peer) = call {
                                    tracing::debug!("voice: {} байт -> звонок {}", pkt_len, short_id(peer));
                                    if let Some(list) = mesh_d.conns.lock().unwrap().get(&peer) {
                                        for conn in list {
                                            let _ = conn.send_datagram(bytes.clone());
                                        }
                                    }
                                } else {
                                    tracing::debug!("voice: {} байт -> пирам", pkt_len);
                                    for list in mesh_d.conns.lock().unwrap().values() {
                                        for conn in list {
                                            let _ = conn.send_datagram(bytes.clone());
                                        }
                                    }
                                }
                            }
                            None => break, // capture умер — голоса не будет, выходим
                        }
                    }
                }
            }
        });
    }

    Ok(mesh)
}

async fn try_dial(mesh: &Mesh, endpoint: &Endpoint, peer: &DiscoveredPeer, seen: &mut HashSet<PeerId>) {
    if !seen.insert(peer.id) {
        return;
    }
    match dial_and_spawn(mesh, endpoint, peer).await {
        Ok(()) => tracing::info!("пир {} на связи", peer.addr),
        Err(e) => {
            tracing::warn!("коннект к {}: {e}", peer.addr);
            seen.remove(&peer.id); // пир может появиться позже — разрешаем ретрай
        }
    }
}

/// DIAL одного пира + hello + фоновый ридер.
async fn dial_and_spawn(mesh: &Mesh, endpoint: &Endpoint, peer: &DiscoveredPeer) -> Result<()> {
    let conn = dial(endpoint, peer.addr, &peer.cert).await?;
    tracing::info!("соединение с {} установлено", peer.addr);
    let conn = Arc::new(conn);
    mesh.addr_peer.lock().unwrap().insert(peer.addr, peer.id);
    let hello = mesh.hello_bytes();
    let _ = conn.send_datagram(bytes::Bytes::from(hello));
    spawn_reader(mesh.clone(), conn);
    Ok(())
}

/// Фоновый ридер одного соединения: hello/чат/голос, cleanup при разрыве.
fn spawn_reader(mesh: Mesh, conn: Arc<Connection>) {
    let addr = conn.remote_address();
    tokio::spawn(async move {
        let mut decoder = match OpusDecoder::new() {
            Ok(d) => d,
            Err(e) => {
                tracing::error!("декодер: {e}");
                return;
            }
        };
        let mut buf = vec![0f32; FRAME_SAMPLES * 6]; // до 120 мс
        let mut peer_id: Option<PeerId> = None;
        loop {
            match conn.read_datagram().await {
                Ok(bytes) => match decode(&bytes) {
                    Ok(Wire::Hello {
                        peer_id: pid,
                        display_name,
                        founder,
                        profile,
                    }) => {
                        mesh.addr_peer.lock().unwrap().insert(addr, pid);
                        peer_id = Some(pid);
                        register_conn(&mesh, pid, conn.clone());
                        // ✅: vouche валиден и привязан именно к этому peer_id.
                        // Проверяем даже на повторных hello (основатель мог
                        // создать creator.key после первого соединения).
                        if let Some(v) = founder {
                            if v.target == pid && v.verify() {
                                emit(MeshEvent::FounderVouch { peer_id: pid });
                            }
                        }
                        if mesh.greeted.lock().unwrap().insert(pid) {
                            emit(MeshEvent::PeerJoined {
                                peer_id: pid,
                                name: display_name,
                                profile,
                            });
                        } else {
                            // Повторный hello от уже известного пира (смена имени,
                            // второе соединение): обновляем имя в списке.
                            emit(MeshEvent::PeerRenamed {
                                peer_id: pid,
                                name: display_name,
                                profile,
                            });
                        }
                    }
                    Ok(Wire::Chat { from, chat, text, id }) => {
                        // дедуп: одна и та же фраза может прийти дубликатами.
                        let mut seen = mesh.seen_msgs.lock().unwrap();
                        if seen.entry(from).or_default().insert(id) {
                            if seen.len() > 5000 {
                                seen.clear();
                            }
                            emit(MeshEvent::Chat { from, chat, text, id });
                        }
                    }
                    Ok(Wire::Delete { from, chat, id }) => {
                        emit(MeshEvent::Deleted { from, chat, id });
                    }
                    Ok(Wire::Vouch { v }) => {
                        // Основатель пометил нас: проверяем подпись и привязку,
                        // сохраняем на диск и рассылаем свежие hello со ✅.
                        if v.target == mesh.my_id && v.verify() {
                            let fresh = mesh
                                .vouch
                                .lock()
                                .unwrap()
                                .as_ref()
                                .map(|old| old.ts != v.ts)
                                .unwrap_or(true);
                            *mesh.vouch.lock().unwrap() = Some(v);
                            if fresh {
                                save_vouch(mesh.vouch.lock().unwrap().as_ref().unwrap());
                                mesh.resend_hellos();
                                tracing::info!("основатель выдал нам галочку ✅");
                            }
                        }
                    }
                    Ok(Wire::Ring { from }) => {
                        // Входящий звонок: первый ринг выигрывает. Если уже
                        // занято (наш звонок/другой ринг) — сразу шлём RingEnd,
                        // чтобы звонящий не висел в ожидании.
                        let mut inc = mesh.incoming.lock().unwrap();
                        if inc.is_none() {
                            *inc = Some(from);
                            drop(inc);
                            emit(MeshEvent::Ring { from });
                        } else {
                            drop(inc);
                            let _ = conn.send_datagram(bytes::Bytes::from(
                                encode(&Wire::RingEnd { from: mesh.my_id }),
                            ));
                        }
                    }
                    Ok(Wire::RingAck { from }) => {
                        // Ответ на наш звонок: стейт ставим, если звонок не занят
                        // (устаревший ack после отмены — игнор).
                        let mut call = mesh.call.lock().unwrap();
                        if call.is_none() {
                            *call = Some(from);
                            emit(MeshEvent::RingAck { from });
                        }
                    }
                    Ok(Wire::RingEnd { from }) => {
                        // Звонок закончен/отклонён — чистим состояние.
                        let mut call = mesh.call.lock().unwrap();
                        if *call == Some(from) {
                            *call = None;
                        }
                        drop(call);
                        let mut inc = mesh.incoming.lock().unwrap();
                        if *inc == Some(from) {
                            *inc = None;
                        }
                        emit(MeshEvent::RingEnd { from });
                    }
                    Ok(Wire::VoiceFrame { from, payload, .. }) => {
                        // Во время звонка играем только голос собеседника.
                        let call = *mesh.call.lock().unwrap();
                        if call.is_some() && call != Some(from) {
                            continue; // чужой голос во время звонка — молча дропаем
                        }
                        tracing::debug!("voice: принял {} байт от {}", payload.len(), short_id(from));
                        if let Ok(n) = decoder.decode(&payload, &mut buf) {
                            // sender клонируем до await — MutexGuard не Send
                            let tx = mesh.out_tx.lock().unwrap().clone();
                            let _ = tx.send(buf[..n].to_vec()).await;
                        }
                        emit(MeshEvent::Voice { from });
                    }
                    Err(e) => tracing::debug!("decode: {e}"),
                },
                Err(e) => {
                    tracing::info!("пир {addr} отключился: {e}");
                    if let Some(pid) = peer_id {
                        drop_conn(&mesh, pid, &conn);
                    }
                    break;
                }
            }
        }
    });
}

// ─────────────── звуки: бипи уведомлений и рингтон (синусы, без файлов) ───────────────

/// Синусный тон 48 кГц (моно) с плавным fade по краям — без щелчков.
fn beep_tone(freq: f32, dur: Duration) -> Vec<f32> {
    let sr = mc_audio::SAMPLE_RATE as f32;
    let n = (sr * dur.as_secs_f32()) as usize;
    let fade = (n / 20).max(1) as f32; // 5% края — fade против щелчка
    (0..n)
        .map(|i| {
            let rise = (i as f32 / fade).min(1.0);
            let fall = ((n - i) as f32 / fade).min(1.0);
            let t = i as f32 / sr;
            (t * freq * std::f32::consts::TAU).sin() * rise.min(fall) * 0.25
        })
        .collect()
}

/// Короткий бип «пришло сообщение» (из update — главный поток, не рантайм).
fn notify_beep(out_tx: &Arc<Mutex<mpsc::Sender<Vec<f32>>>>) {
    if let Ok(tx) = out_tx.lock() {
        let _ = tx.blocking_send(beep_tone(880.0, Duration::from_millis(120)));
    }
}

/// Рингтон: два тона + пауза, по кругу; пока incoming = Some — фонит,
/// иначе молча выходит. Отдельный std-поток (не таск рантайма).
fn spawn_ringtone(
    out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    incoming: Arc<Mutex<Option<PeerId>>>,
) {
    std::thread::spawn(move || {
        loop {
            if incoming.lock().unwrap().is_none() {
                return;
            }
            for (freq, dur_ms) in [(1000.0f32, 350u64), (1300.0, 350)] {
                let tone = beep_tone(freq, Duration::from_millis(dur_ms));
                if let Ok(tx) = out_tx.lock() {
                    let _ = tx.blocking_send(tone);
                }
                // Пауза 1с шагами по 50мс — ответ/отклонение заметно быстро.
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(50));
                    if incoming.lock().unwrap().is_none() {
                        return;
                    }
                }
            }
        }
    });
}

// ─────────────── CLI-режим (--cli) ───────────────

async fn run_cli() -> Result<()> {
    let mut rx = EVENTS.get().unwrap().subscribe();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                match line {
                    // Массовой рассылки больше нет — stdin CLI игнорируем.
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            ev = rx.recv() => match ev {
                Ok(MeshEvent::Chat { from, text, .. }) => println!("[{}] {text}", short_id(from)),
                Ok(MeshEvent::PeerJoined { peer_id, name, .. }) => {
                    println!("== на связи: {name} [{}] ==", short_id(peer_id));
                }
                Ok(MeshEvent::PeerLeft { peer_id }) => {
                    println!("== пир [{}] отключился ==", short_id(peer_id));
                }
                Ok(_) => {}
                Err(_) => break,
            },
        }
    }
    Ok(())
}

// ─────────────── GUI (iced 0.14) ───────────────

use iced::widget::{
    button, column, container, pick_list, progress_bar, qr_code, row, rule, scrollable, slider,
    space, text, text_input, toggler, Column, Row,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Pixels, Size, Theme};

struct PeerState {
    name: String,
    last_spoke: Option<Instant>,
    /// пир — основатель (валидный vouche в Hello) — ✅ в списке и чате
    is_founder: bool,
    /// публичный профиль (имя/фамилия/телефон из Hello) — может отсутствовать
    profile: Option<Profile>,
}

struct ChatLine {
    who: String,
    ts: String,
    system: bool,
    text: String,
    mine: bool,
    /// Когда отправлено — окно удаления 60 секунд (только свои сообщения).
    sent_at: Option<Instant>,
    /// Wire-id сообщения — для удаления и удалённого removal.
    msg_id: Option<u64>,
}

/// Текущее время как "HH:MM" (локальное).
fn now_hhmm() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Chat,
    Settings,
}

/// Идентификатор чата: личка по пиру или группа по коду.
/// «Система» — локальный лог событий (подключения, баны), в сеть не уходит.
#[derive(Clone, PartialEq, Eq, Debug)]
enum ChatId {
    System,
    Dm(PeerId),
    Group(String),
}

impl ChatId {
    /// Сетевой тег для отправки. У «Системы» тега нет — сообщения не уходят.
    fn tag(&self) -> Option<ChatTag> {
        match self {
            ChatId::System => None,
            ChatId::Dm(p) => Some(ChatTag::Personal(*p)),
            ChatId::Group(g) => Some(ChatTag::Group(g.clone())),
        }
    }

    /// У лички и групп есть QR-приглашение, у системного лога — нет.
    fn has_qr(&self) -> bool {
        !matches!(self, ChatId::System)
    }

    /// Ключ для persisted-имени (chatnames.txt): dm:<hex> или group:<code>.
    /// У «Системы» ключа нет — её имя не переименовывается.
    fn key(&self) -> Option<String> {
        match self {
            ChatId::System => None,
            ChatId::Dm(p) => Some(format!("dm:{}", p.to_hex())),
            ChatId::Group(g) => Some(format!("group:{g}")),
        }
    }
}

struct ChatMeta {
    id: ChatId,
    lines: Vec<ChatLine>,
    unread: u32,
}

struct App {
    mesh: Mesh,
    my_name: String,
    name_draft: String,
    my_id: PeerId,
    peers: HashMap<PeerId, PeerState>,
    /// Отдельные чаты: системный лог, личка по пирам, группы по коду.
    chats: Vec<ChatMeta>,
    active_chat: usize,
    /// раскрыто подменю «⋯» в шапке чата
    menu_open: bool,
    /// QR-панель в текущем чате открыта
    qr_open: bool,
    /// Данные QR текущего чата (живут тут — widget borrows them)
    qr_data: Option<qr_code::Data>,
    /// Ссылка-приглашение текущего чата (текст под QR, копируется)
    invite: Option<String>,
    /// код группы в поле ввода (создать/войти)
    group_code: String,
    /// ссылка-приглашение в поле «Подключить» (сайдбар)
    connect_draft: String,
    /// Свои имена чатов: ключ (ChatId::key) -> имя (chatnames.txt)
    chat_names: HashMap<String, String>,
    /// инлайн-поле переименования открыто (меню «⋯»)
    rename_open: bool,
    rename_draft: String,
    /// поисковый запрос: фильтрует пиров и чаты в сайдбаре
    search_query: String,
    /// черновики публичного профиля (настройки)
    first_draft: String,
    last_draft: String,
    phone_draft: String,
    /// DHT: черновик bootstrap-узла + включён ли (dht_on.txt)
    dht_boot_draft: String,
    dht_on: bool,
    /// мой публичный адрес (host:port) для ссылок-приглашений; None — только LAN
    my_addr: Option<String>,
    /// черновик «Мой адрес» в настройках
    my_addr_draft: String,
    /// мы основатель (creator.key есть) — ✅ на своих строках
    my_founder: bool,
    input: String,
    muted: bool,
    /// Активный звонок (пир): баннер «Идём звонок» + «Завершить».
    call: Option<PeerId>,
    /// Исходящий звонок: Ring отправлен, ждём RingAck («Отменить звонок»).
    calling: Option<PeerId>,
    /// Входящий звонок: рингтон, «Ответить/Отклонить».
    incoming: Option<PeerId>,
    /// Когда зазвонил входящий — авто-отмена через 30с (Tick).
    ring_since: Option<Instant>,
    /// Тосты на экране: (текст, момент создания) — тухнут через 5с.
    toasts: Vec<(String, Instant)>,
    /// Мьют микрофона до звонка — вернуть после завершения (без персиста).
    muted_before_call: Option<bool>,
    mic_level: f32,
    mic_devices: Vec<String>,
    spk_devices: Vec<String>,
    mic_selected: String,
    spk_selected: String,
    recover_pass: String,
    recover_code: String,
    /// забаненные за имперсонацию госорганов — не спамим чат повторами
    banned: HashSet<PeerId>,
    /// в настройках чата разрешена нецензурная лексика (мат не прячется и не блокируется)
    allow_profanity: bool,
    /// отправка ссылок разрешена юзером (по умолчанию запрещена)
    allow_links: bool,
    screen: Screen,
    /// масштаб интерфейса 0.75..=2.0 (Ctrl+= / Ctrl+- / Ctrl+0)
    ui_scale: f32,
}

/// Масштаб интерфейса: читается из ui_scale.txt, clamp 0.75..=2.0.
fn load_ui_scale() -> f32 {
    read_saved_device("ui_scale.txt")
        .and_then(|s| s.parse::<f32>().ok())
        .map(|v| v.clamp(0.75, 2.0))
        .unwrap_or(1.0)
}

/// Свои имена чатов: chatnames.txt — строки «ключ имя» (режем по первому
/// пробелу, без serde). Ключи: dm:<hex> / group:<code> — см. ChatId::key.
fn load_chat_names() -> HashMap<String, String> {
    read_saved_device("chatnames.txt")
        .map(|s| {
            s.lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once(' ')?;
                    let k = k.trim();
                    let v = v.trim();
                    (!k.is_empty() && !v.is_empty()).then(|| (k.to_string(), v.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn save_chat_names(names: &HashMap<String, String>) {
    let mut lines: Vec<String> = names
        .iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect();
    lines.sort();
    save_device("chatnames.txt", Some(&lines.join("\n")));
}

#[derive(Clone)]
enum Message {
    InputChanged(String),
    Send,
    ToggleMic,
    Tick,
    MeshEvent(MeshEvent),
    MicDevice(String),
    SpkDevice(String),
    NameChanged(String),
    SaveName,
    RecoverPassChanged(String),
    RecoverCodeChanged(String),
    ExportRecovery,
    ImportRecovery,
    CopyName,
    CopyPeerId,
    ToggleProfanity,
    ToggleLinks,
    ToggleMenu,
    /// Удалить своё сообщение (<60с): индекс строки в текущем чате.
    DeleteLine(usize),
    /// Показ/скрытие QR-панели (QR + ссылка-приглашение) в текущем чате.
    ToggleQr,
    /// Скопировать ссылку-приглашение текущего чата.
    CopyInvite,
    /// Черновик поля «Подключить по ссылке» (сайдбар).
    ConnectChanged(String),
    /// Подключиться по вставленной ссылке-приглашению.
    ConnectInvite,
    /// Итог ручного подключения (async dial).
    ConnectDone(Result<InviteKind, String>),
    /// Черновик «Мой адрес» (настройки).
    MyAddrChanged(String),
    /// Сохранить «Мой адрес» — подставляется в ссылки-приглашения.
    MyAddrSave,
    /// Основатель выдаёт ✅ выбранному пиру.
    VouchPeer(PeerId),
    OpenChat(usize),
    /// Позвонить пиру (личка): Ring + ожидание ответа.
    CallPeer(PeerId),
    /// Ответить на входящий звонок (RingAck).
    AnswerCall,
    /// Отклонить входящий звонок (RingEnd).
    DeclineCall,
    /// Отменить исходящий звонок (RingEnd).
    CancelCall,
    /// Завершить активный звонок (RingEnd).
    EndCall,
    /// Удалить текущий чат (личка/группа) — только локально.
    DeleteChat,
    OpenDm(PeerId),
    CreateGroup,
    GroupCodeChanged(String),
    JoinGroup,
    CreateFounderKey,
    SwitchScreen(Screen),
    ScaleUp,
    ScaleDown,
    ScaleReset,
    ScaleSet(f32),
    /// Публичный профиль: черновики имя/фамилия/телефон + сохранение.
    FirstChanged(String),
    LastChanged(String),
    PhoneChanged(String),
    SaveProfile,
    /// Переименование чата: открыть инлайн-поле / черновик / сохранить.
    OpenRename,
    RenameChanged(String),
    SaveRename,
    CancelRename,
    /// Поисковый запрос: фильтрует пиров и чаты в сайдбаре.
    SearchChanged(String),
    /// DHT: черновик bootstrap-узла + включение (односторонее за сессию).
    DhtBootChanged(String),
    ToggleDht,
}

/// Ссылка-приглашение чата: `meshcall:peer:<id>[@host:port][?cert=<hex>]`
/// или `meshcall:group:<code>[@host:port][?cert=<hex>]`. Адрес и сертификат
/// опциональны: без адреса пир ищется только в LAN (broadcast/DHT), сертификат
/// пинит пира при прямом dial-е. У лобби приглашений нет.
fn invite_payload(
    id: &ChatId,
    my_id: PeerId,
    my_addr: Option<&str>,
    cert_hex: &str,
) -> Option<String> {
    let mut payload = match id {
        ChatId::System => return None,
        ChatId::Group(code) => format!("meshcall:group:{code}"),
        ChatId::Dm(_) => format!("meshcall:peer:{}", my_id.to_hex()),
    };
    if let Some(addr) = my_addr {
        payload.push_str(&format!("@{addr}"));
    }
    payload.push_str(&format!("?cert={cert_hex}"));
    Some(payload)
}

/// Что за приглашение: личный пир или группа.
#[derive(Clone)]
enum InviteKind {
    Peer(PeerId),
    Group(String),
}

/// Разобранная ссылка-приглашение.
struct ParsedInvite {
    kind: InviteKind,
    addr: Option<SocketAddr>,
    cert_der: Option<Vec<u8>>,
}

/// Разбор ссылки-приглашения (см. invite_payload про формат).
fn parse_invite(s: &str) -> Result<ParsedInvite> {
    let s = s.trim();
    let rest = s
        .strip_prefix("meshcall:")
        .context("это не ссылка meshcall — должна начинаться с «meshcall:»")?;
    let (base, query) = match rest.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (rest, None),
    };
    let (core, addr_str) = match base.split_once('@') {
        Some((c, a)) => (c, Some(a)),
        None => (base, None),
    };

    let mut cert_der = None;
    if let Some(q) = query {
        if let Some(cert) = q.strip_prefix("cert=") {
            cert_der =
                Some(hex_decode(cert).context("сертификат в ссылке повреждён (не hex)")?);
        }
    }

    let addr = match addr_str {
        Some(a) => Some(
            a.parse::<SocketAddr>()
                .with_context(|| format!("адрес «{a}» неверный — нужен host:port"))?,
        ),
        None => None,
    };

    let kind = if let Some(pid) = core.strip_prefix("peer:") {
        InviteKind::Peer(PeerId::from_hex(pid).context("peer-id в ссылке неверный")?)
    } else if let Some(code) = core.strip_prefix("group:") {
        if code.is_empty() {
            bail!("пустой код группы в ссылке");
        }
        InviteKind::Group(code.to_string())
    } else {
        bail!("в ссылке нет ни «peer:», ни «group:»");
    };
    Ok(ParsedInvite {
        kind,
        addr,
        cert_der,
    })
}

/// Ручное подключение по ссылке: DNS + dial с таймаутом 10с + hello.
/// Cert из ссылки — якорь доверия (наш CA пира), без него dial не пройти.
async fn connect_manual(mesh: Mesh, inv: ParsedInvite) -> Result<InviteKind> {
    let addr = inv
        .addr
        .context("в ссылке нет адреса — такой пир ищется только в LAN")?;
    let cert_der = inv
        .cert_der
        .context("в ссылке нет сертификата — не с чем свериться")?;

    // Адрес может быть доменом, не только IP — резолвим.
    let target = tokio::net::lookup_host(&addr)
        .await
        .with_context(|| format!("«{addr}» не резолвится"))?
        .next()
        .context("«{addr}» не резолвится")?;

    let conn = tokio::time::timeout(std::time::Duration::from_secs(10), dial(&mesh.endpoint, target, &cert_der))
        .await
        .context("пир не ответил за 10 секунд (порт закрыт или фильтруется)")?
        .with_context(|| format!("не вышло на связи с {target}"))?;

    let conn = Arc::new(conn);
    let hello = mesh.hello_bytes();
    let _ = conn.send_datagram(bytes::Bytes::from(hello));
    // hello-хендлер сам привяжет addr->peer_id и поднимет PeerJoined.
    spawn_reader(mesh.clone(), conn);

    Ok(inv.kind)
}

impl App {
    fn new(mesh: Mesh) -> Self {
        let devices = mc_audio::list_devices();
        let mic_devices: Vec<String> = devices
            .iter()
            .filter(|(_, i, _)| *i)
            .map(|(n, _, _)| n.clone())
            .collect();
        let spk_devices: Vec<String> = devices
            .iter()
            .filter(|(_, _, o)| *o)
            .map(|(n, _, _)| n.clone())
            .collect();
        let mic_selected = mesh
            .audio
            .mic_device
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| mc_audio::input_device_name().unwrap_or_default());
        let spk_selected = mesh
            .audio
            .spk_device
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| mc_audio::output_device_name().unwrap_or_default());
        let my_name = mesh.my_name.lock().unwrap().clone();
        let my_founder = mesh.creator.is_some();
        let my_muted = mesh.mute.load(Ordering::Relaxed);
        Self {
            my_id: mesh.my_id,
            my_name: my_name.clone(),
            name_draft: my_name,
            mesh,
            peers: HashMap::new(),
            chats: vec![ChatMeta {
                id: ChatId::System,
                lines: Vec::new(),
                unread: 0,
            }],
            active_chat: 0,
            menu_open: false,
            qr_open: false,
            qr_data: None,
            invite: None,
            group_code: String::new(),
            connect_draft: String::new(),
            my_addr: read_saved_device("myaddr.txt"),
            my_addr_draft: read_saved_device("myaddr.txt").unwrap_or_default(),
            my_founder,
            input: String::new(),
            muted: my_muted,
            call: None,
            calling: None,
            incoming: None,
            ring_since: None,
            toasts: Vec::new(),
            muted_before_call: None,
            mic_level: 0.0,
            mic_devices,
            spk_devices,
            mic_selected,
            spk_selected,
            recover_pass: String::new(),
            recover_code: String::new(),
            banned: HashSet::new(),
            allow_profanity: read_saved_device("profanity.txt").is_some_and(|s| s == "1"),
            allow_links: read_saved_device("links.txt").is_some_and(|s| s == "1"),
            screen: Screen::Chat,
            ui_scale: load_ui_scale(),
            chat_names: load_chat_names(),
            rename_open: false,
            rename_draft: String::new(),
            search_query: String::new(),
            first_draft: read_saved_device("first.txt").unwrap_or_default(),
            last_draft: read_saved_device("last.txt").unwrap_or_default(),
            phone_draft: read_saved_device("phone.txt").unwrap_or_default(),
            dht_boot_draft: String::new(),
            dht_on: read_saved_device("dht_on.txt").is_some_and(|s| s == "1"),
        }
    }

    /// Линии активного чата.
    fn chat_mut(&mut self) -> &mut Vec<ChatLine> {
        &mut self.chats[self.active_chat].lines
    }

    /// Индекс чата по id; если нет — создать в конце списка.
    fn ensure_chat(&mut self, id: ChatId) -> usize {
        if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            return i;
        }
        self.chats.push(ChatMeta {
            id,
            lines: Vec::new(),
            unread: 0,
        });
        self.chats.len() - 1
    }

    /// Открыть чат и сбросить непрочитанное.
    fn open_chat(&mut self, id: ChatId) {
        let i = self.ensure_chat(id);
        self.active_chat = i;
        self.chats[i].unread = 0;
        self.menu_open = false;
    }

    /// Тост на экране (тухнет через 5с — чистит Tick).
    fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push((text.into(), Instant::now()));
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    /// Отображаемое имя пира (баннер/тосты).
    fn peer_name(&self, id: PeerId) -> String {
        self.peers
            .get(&id)
            .map(|ps| ps.name.clone())
            .unwrap_or_else(|| short_id(id))
    }

    /// Завершение звонка/ринга: сброс всего стейта + возврат мьюта микрофона.
    /// mic_mute.txt не трогаем — там и так состояние «до звонка».
    fn end_call(&mut self) {
        *self.mesh.call.lock().unwrap() = None;
        *self.mesh.incoming.lock().unwrap() = None;
        self.call = None;
        self.calling = None;
        self.incoming = None;
        self.ring_since = None;
        if let Some(m) = self.muted_before_call.take() {
            self.muted = m;
            self.mesh.mute.store(m, Ordering::Relaxed);
        }
    }

    fn chat_title(&self, id: &ChatId) -> String {
        // Свое имя чата важнее автогенерируемого.
        if let Some(key) = id.key() {
            if let Some(name) = self.chat_names.get(&key) {
                return name.clone();
            }
        }
        match id {
            ChatId::System => "Система".into(),
            ChatId::Dm(p) => self
                .peers
                .get(p)
                .map(|ps| {
                    if ps.is_founder {
                        format!("✅ @{}", ps.name)
                    } else {
                        format!("@{}", ps.name)
                    }
                })
                .unwrap_or_else(|| format!("@{}", short_id(*p))),
            ChatId::Group(g) => format!("группа {}", g),
        }
    }
}

fn update(app: &mut App, msg: Message) -> iced::Task<Message> {
    match msg {
        Message::InputChanged(s) => {
            app.input = s;
            iced::Task::none()
        }
        Message::Send => {
            let text = app.input.trim().to_string();
            if !text.is_empty() {
                let prof_hit = if app.allow_profanity {
                    None
                } else {
                    profanity::check(&text)
                };
                if let Some(hit) = illicit::check(&text) {
                    // Сообщение с запрещённым контентом не уходит в сеть.
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!(
                            "сообщение заблокировано фильтром: {} (совпадение: «{}»)",
                            illicit_category_name(hit.category),
                            hit.token
                        ),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if let Some(token) = prof_hit {
                    // Мат и оскорбления в собственных сообщениях тоже не уходят
                    // (если не разрешены в настройках).
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!(
                            "сообщение заблокировано фильтром: нецензурная лексика (совпадение: «{}»)",
                            token
                        ),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if !app.allow_links && links::contains_link(&text) {
                    // Ссылки без разрешения юзера не уходят в сеть.
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "сообщение заблокировано: ссылка без разрешения юзера (разрешите отправку ссылок в меню «⋯»)".into(),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if let Some(tag) = app.chats[app.active_chat].id.tag() {
                    let msg_id = app.mesh.send_chat(&tag, &text);
                    let who = if app.my_founder {
                        format!("✅ {}", app.my_name)
                    } else {
                        app.my_name.clone()
                    };
                    app.chat_mut().push(ChatLine {
                        who,
                        ts: now_hhmm(),
                        system: false,
                        text,
                        mine: true,
                        sent_at: Some(Instant::now()),
                        msg_id: Some(msg_id),
                    });
                    app.input.clear();
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::ToggleMic => {
            app.muted = !app.muted;
            app.mesh.mute.store(app.muted, Ordering::Relaxed);
            save_device(
                "mic_mute.txt",
                Some(if app.muted { "1" } else { "0" }),
            );
            if app.muted {
                app.mic_level = 0.0;
            }
            iced::Task::none()
        }
        Message::ToggleProfanity => {
            // Тихо: без системных строк в чате — статус виден в меню «⋯».
            app.allow_profanity = !app.allow_profanity;
            save_device(
                "profanity.txt",
                Some(if app.allow_profanity { "1" } else { "0" }),
            );
            iced::Task::none()
        }
        Message::ToggleLinks => {
            app.allow_links = !app.allow_links;
            save_device("links.txt", Some(if app.allow_links { "1" } else { "0" }));
            iced::Task::none()
        }
        Message::ToggleMenu => {
            app.menu_open = !app.menu_open;
            iced::Task::none()
        }
        Message::ToggleQr => {
            if app.qr_open {
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            } else if let Some(payload) = invite_payload(
                &app.chats[app.active_chat].id,
                app.my_id,
                app.my_addr.as_deref(),
                &app.mesh.cert_hex,
            ) {
                if let Ok(data) = qr_code::Data::new(payload.clone()) {
                    app.invite = Some(payload);
                    app.qr_data = Some(data);
                    app.qr_open = true;
                }
            }
            iced::Task::none()
        }
        Message::CopyInvite => match app.invite.clone() {
            Some(link) => iced::clipboard::write(link),
            None => iced::Task::none(),
        },
        Message::ConnectChanged(s) => {
            app.connect_draft = s;
            iced::Task::none()
        }
        Message::ConnectInvite => {
            let draft = app.connect_draft.trim().to_string();
            if draft.is_empty() {
                iced::Task::none()
            } else {
                let mesh = app.mesh.clone();
                iced::Task::perform(
                    async move {
                        match parse_invite(&draft) {
                            Ok(inv) => {
                                connect_manual(mesh, inv).await.map_err(|e| format!("{e:#}"))
                            }
                            Err(e) => Err(format!("{e:#}")),
                        }
                    },
                    Message::ConnectDone,
                )
            }
        }
        Message::ConnectDone(res) => {
            match res {
                Ok(InviteKind::Peer(pid)) => {
                    app.connect_draft.clear();
                    let idx = app.ensure_chat(ChatId::System);
                    app.chats[idx].lines.push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!(
                            "✅ подключено к {} — пир появится в списке участников",
                            short_id(pid)
                        ),
                        mine: false,
                        sent_at: None,
                        msg_id: None,
                    });
                }
                Ok(InviteKind::Group(code)) => {
                    app.connect_draft.clear();
                    app.open_chat(ChatId::Group(code));
                    app.screen = Screen::Chat;
                    app.qr_open = false;
                    app.qr_data = None;
                    app.invite = None;
                }
                Err(e) => {
                    let idx = app.ensure_chat(ChatId::System);
                    app.chats[idx].lines.push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("подключение не вышло: {e}"),
                        mine: false,
                        sent_at: None,
                        msg_id: None,
                    });
                }
            }
            trim_chat(app);
            iced::Task::none()
        }
        Message::MyAddrChanged(s) => {
            app.my_addr_draft = s;
            iced::Task::none()
        }
        Message::MyAddrSave => {
            let a = app.my_addr_draft.trim().to_string();
            app.my_addr = if a.is_empty() { None } else { Some(a.clone()) };
            save_device("myaddr.txt", Some(&a));
            iced::Task::none()
        }
        Message::DeleteLine(idx) => {
            // Своё сообщение молча удаляем у себя и шлём Delete всем пирам.
            if let Some(line) = app.chats[app.active_chat].lines.get(idx) {
                if line.mine {
                    if let Some(id) = line.msg_id {
                        if let Some(tag) = app.chats[app.active_chat].id.tag() {
                            app.mesh.send_delete(&tag, id);
                        }
                    }
                    app.chats[app.active_chat].lines.remove(idx);
                }
            }
            iced::Task::none()
        }
        Message::VouchPeer(peer_id) => {
            let name = app
                .peers
                .get(&peer_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| short_id(peer_id));
            if app.mesh.send_vouch(peer_id) {
                let idx = app.ensure_chat(ChatId::System);
                app.chats[idx].lines.push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("✅ {name} — поручительство выдано"),
                    mine: false,
                    sent_at: None,
                    msg_id: None,
                });
                trim_chat_at(app, idx);
            } else {
                let idx = app.ensure_chat(ChatId::System);
                app.chats[idx].lines.push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("пир офлайн — vouche не выдан ({name})"),
                    mine: false,
                    sent_at: None,
                    msg_id: None,
                });
                trim_chat_at(app, idx);
            }
            iced::Task::none()
        }
        Message::OpenChat(idx) => {
            if idx < app.chats.len() {
                app.active_chat = idx;
                app.chats[idx].unread = 0;
                app.menu_open = false;
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            }
            iced::Task::none()
        }
        Message::OpenDm(peer_id) => {
            app.open_chat(ChatId::Dm(peer_id));
            app.screen = Screen::Chat;
            app.qr_open = false;
            app.qr_data = None;
            app.invite = None;
            iced::Task::none()
        }
        Message::CallPeer(peer_id) => {
            // Звонок только когда всё свободно.
            if app.call.is_none() && app.calling.is_none() && app.incoming.is_none() {
                if app.mesh.send_ring(peer_id) {
                    app.calling = Some(peer_id);
                } else {
                    app.toast("пир оффлайн — звонок не состоялся");
                }
            }
            iced::Task::none()
        }
        Message::AnswerCall => {
            if let Some(peer) = app.incoming.take() {
                app.ring_since = None;
                *app.mesh.incoming.lock().unwrap() = None; // рингтон утихнет
                *app.mesh.call.lock().unwrap() = Some(peer);
                if app.mesh.send_ring_ack(peer) {
                    app.call = Some(peer);
                    // Во время звонка микрофон сам включается (без персиста).
                    app.muted_before_call = Some(app.muted);
                    app.muted = false;
                    app.mesh.mute.store(false, Ordering::Relaxed);
                    app.open_chat(ChatId::Dm(peer));
                    app.screen = Screen::Chat;
                    app.qr_open = false;
                    app.qr_data = None;
                    app.invite = None;
                } else {
                    app.end_call();
                    app.toast("звонок не состоялся — пир оффлайн");
                }
            }
            iced::Task::none()
        }
        Message::DeclineCall => {
            if let Some(peer) = app.incoming.take() {
                app.mesh.send_ring_end(peer);
                app.end_call();
            }
            iced::Task::none()
        }
        Message::CancelCall => {
            if let Some(peer) = app.calling.take() {
                app.mesh.send_ring_end(peer);
            }
            iced::Task::none()
        }
        Message::EndCall => {
            if let Some(peer) = app.call.take() {
                app.mesh.send_ring_end(peer);
                app.end_call();
                app.toast("звонок завершён");
            }
            iced::Task::none()
        }
        Message::DeleteChat => {
            // Личка/группа удаляется локально; «Система» не удаляется.
            if let Some(key) = app.chats.get(app.active_chat).and_then(|c| c.id.key()) {
                app.chats.remove(app.active_chat);
                if app.active_chat >= app.chats.len() {
                    app.active_chat = app.chats.len() - 1; // System всегда на 0
                }
                app.chat_names.remove(&key);
                save_chat_names(&app.chat_names);
                app.menu_open = false;
            }
            iced::Task::none()
        }
        Message::CreateGroup => {
            // Новая группа: код = короткий hex id, его передаём участникам.
            let code = short_id(PeerId::random());
            app.group_code = code.clone();
            app.open_chat(ChatId::Group(code));
            app.screen = Screen::Chat;
            app.qr_open = false;
            app.qr_data = None;
            app.invite = None;
            iced::Task::none()
        }
        Message::GroupCodeChanged(s) => {
            app.group_code = s;
            iced::Task::none()
        }
        Message::JoinGroup => {
            let code = app.group_code.trim().to_string();
            if !code.is_empty() {
                app.open_chat(ChatId::Group(code));
                app.screen = Screen::Chat;
                app.qr_open = false;
                app.qr_data = None;
                app.invite = None;
            }
            iced::Task::none()
        }
        Message::CreateFounderKey => {
            match create_creator_key() {
                Ok(key) => {
                    app.mesh.creator = Some(Arc::new(key));
                    app.my_founder = true;
                    app.mesh.resend_hellos();
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "ключ основателя создан ✅ — при подключении вас пометят галочкой".into(),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("не удалось создать ключ основателя: {e}"),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::SwitchScreen(screen) => {
            app.screen = screen;
            iced::Task::none()
        }
        Message::ScaleUp => {
            app.ui_scale = (app.ui_scale + 0.05).clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::ScaleDown => {
            app.ui_scale = (app.ui_scale - 0.05).clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::ScaleReset => {
            app.ui_scale = 1.0;
            save_device("ui_scale.txt", Some("1.00"));
            iced::Task::none()
        }
        Message::ScaleSet(v) => {
            app.ui_scale = v.clamp(0.75, 2.0);
            save_device("ui_scale.txt", Some(&format!("{:.2}", app.ui_scale)));
            iced::Task::none()
        }
        Message::MicDevice(name) => {
            if app.mesh.audio.mic_device.lock().unwrap().as_deref() != Some(name.as_str()) {
                match app.mesh.audio.set_mic_device(Some(name.clone())) {
                    Ok(effective) => {
                        app.mic_selected = effective.unwrap_or_default();
                    }
                    Err(e) => {
                        tracing::warn!("смена микрофона: {e}");
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("микрофон не переключился: {e}"),
                            mine: false,
                        sent_at: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                }
            }
            iced::Task::none()
        }
        Message::SpkDevice(name) => {
            if app.mesh.audio.spk_device.lock().unwrap().as_deref() != Some(name.as_str()) {
                match app.mesh.audio.set_spk_device(Some(name.clone())) {
                    Ok(effective) => {
                        app.spk_selected = effective.unwrap_or_default();
                    }
                    Err(e) => {
                        tracing::warn!("смена динамиков: {e}");
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("динамики не переключились: {e}"),
                            mine: false,
                        sent_at: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                }
            }
            iced::Task::none()
        }
        Message::NameChanged(s) => {
            app.name_draft = s;
            iced::Task::none()
        }
        Message::SaveName => {
            let name = app.name_draft.trim().to_string();
            if name.is_empty() {
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: "имя не может быть пустым".into(),
                    mine: false,
                sent_at: None,
                msg_id: None,
                });
                trim_chat(app);
            } else if let Some(reason) = name_blocked(&name) {
                // Своё имя проходит тот же фильтр, что и чужие: с таким именем
                // другие клиенты всё равно отключатся при подключении.
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("нельзя поставить такое имя: {reason}"),
                    mine: false,
                sent_at: None,
                msg_id: None,
                });
                trim_chat(app);
            } else {
                save_device("name.txt", Some(&name));
                *app.mesh.my_name.lock().unwrap() = name.clone();
                app.my_name = name.clone();
                // Разослать свежий hello всем текущим соединениям — новое имя
                // увидят все, кто сейчас онлайн (не только новые подключения).
                app.mesh.resend_hellos();
                app.chat_mut().push(ChatLine {
                    who: "система".into(),
                    ts: now_hhmm(),
                    system: true,
                    text: format!("имя сохранено: @{name} (разослано всем онлайн)"),
                    mine: false,
                sent_at: None,
                msg_id: None,
                });
                trim_chat(app);
            }
            iced::Task::none()
        }
        Message::FirstChanged(s) => {
            app.first_draft = s;
            iced::Task::none()
        }
        Message::LastChanged(s) => {
            app.last_draft = s;
            iced::Task::none()
        }
        Message::PhoneChanged(s) => {
            app.phone_draft = s;
            iced::Task::none()
        }
        Message::SaveProfile => {
            let profile = Profile {
                first: app.first_draft.trim().to_string(),
                last: app.last_draft.trim().to_string(),
                phone: app.phone_draft.trim().to_string(),
            };
            save_device("first.txt", Some(&profile.first));
            save_device("last.txt", Some(&profile.last));
            save_device("phone.txt", Some(&profile.phone));
            *app.mesh.profile.lock().unwrap() = Some(profile.clone());
            // Свежий hello всем онлайн — профиль видят все, кто на связи.
            app.mesh.resend_hellos();
            let full = format!("{} {}", profile.first, profile.last)
                .trim()
                .to_string();
            app.chat_mut().push(ChatLine {
                who: "система".into(),
                ts: now_hhmm(),
                system: true,
                text: format!(
                    "профиль сохранён{} (разослан всем онлайн)",
                    if full.is_empty() {
                        String::new()
                    } else {
                        format!(": {full}")
                    }
                ),
                mine: false,
                sent_at: None,
                msg_id: None,
            });
            trim_chat(app);
            iced::Task::none()
        }
        Message::OpenRename => {
            app.rename_draft = app.chat_title(&app.chats[app.active_chat].id);
            app.rename_open = true;
            app.menu_open = false;
            iced::Task::none()
        }
        Message::RenameChanged(s) => {
            app.rename_draft = s;
            iced::Task::none()
        }
        Message::SaveRename => {
            // Имя чата живёт локально (в сеть не уходит) — фильтр не нужен.
            if let Some(key) = app.chats[app.active_chat].id.key() {
                let name = app.rename_draft.trim().to_string();
                if name.is_empty() {
                    app.chat_names.remove(&key);
                } else {
                    app.chat_names.insert(key, name);
                }
                save_chat_names(&app.chat_names);
            }
            app.rename_open = false;
            iced::Task::none()
        }
        Message::CancelRename => {
            app.rename_open = false;
            iced::Task::none()
        }
        Message::SearchChanged(s) => {
            app.search_query = s;
            iced::Task::none()
        }
        Message::DhtBootChanged(s) => {
            app.dht_boot_draft = s;
            iced::Task::none()
        }
        Message::ToggleDht => {
            // Односторонее за сессию: выключить DHT обратно нельзя — только
            // рестарт приложения (иначе нельзя гарантировать остановку узла).
            if app.dht_on {
                return iced::Task::none();
            }
            let boot = app.dht_boot_draft.trim().to_string();
            let cli: Vec<String> = if boot.is_empty() { vec![] } else { vec![boot] };
            match load_bootstraps(&cli) {
                Ok(bootstraps) => {
                    save_device("dht_on.txt", Some("1"));
                    app.dht_on = true;
                    app.mesh.spawn_dht(bootstraps, vec![]);
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "DHT включён — ищем пиров в интернете".into(),
                        mine: false,
                        sent_at: None,
                        msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("DHT не включён: {e:#}"),
                        mine: false,
                        sent_at: None,
                        msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::RecoverPassChanged(s) => {
            app.recover_pass = s;
            iced::Task::none()
        }
        Message::RecoverCodeChanged(s) => {
            app.recover_code = s;
            iced::Task::none()
        }
        Message::ExportRecovery => {
            let result = identity_files().and_then(|files| {
                let refs: Vec<(&str, &[u8])> = files
                    .iter()
                    .map(|(n, d)| (n.as_str(), d.as_slice()))
                    .collect();
                recovery::encrypt(&app.recover_pass, &refs)
            });
            match result {
                Ok(code) => {
                    app.recover_code = code;
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: "recovery-код готов — сохрани его вместе с козырьком в надёжном месте".into(),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("экспорт не удался: {e}"),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::ImportRecovery => {
            match recovery::decrypt_with(&app.recover_code, &app.recover_pass) {
                Ok(files) => match write_identity_files(&files) {
                    Ok(()) => {
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: "идентичность восстановлена — Перезапусти приложение, чтобы она применилась".into(),
                            mine: false,
                        sent_at: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                    Err(e) => {
                        app.chat_mut().push(ChatLine {
                            who: "система".into(),
                            ts: now_hhmm(),
                            system: true,
                            text: format!("запись файлов не удалась: {e}"),
                            mine: false,
                        sent_at: None,
                        msg_id: None,
                        });
                        trim_chat(app);
                    }
                },
                Err(e) => {
                    app.chat_mut().push(ChatLine {
                        who: "система".into(),
                        ts: now_hhmm(),
                        system: true,
                        text: format!("импорт не удался: {e}"),
                        mine: false,
                    sent_at: None,
                    msg_id: None,
                    });
                    trim_chat(app);
                }
            }
            iced::Task::none()
        }
        Message::CopyName => {
            iced::clipboard::write(format!("@{}", app.my_name))
        }
        Message::CopyPeerId => {
            iced::clipboard::write(app.my_id.to_hex())
        }
        Message::Tick => {
            let now = Instant::now();
            for ps in app.peers.values_mut() {
                if ps
                    .last_spoke
                    .map(|t| now.duration_since(t) > Duration::from_millis(700))
                    .unwrap_or(false)
                {
                    ps.last_spoke = None;
                }
            }
            app.mic_level *= 0.6;
            // Тосты тухнут через 5с.
            app.toasts.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(5));
            // Входящий звонок авто-отменяется через 30с.
            if app.incoming.is_some()
                && app
                    .ring_since
                    .is_some_and(|t| now.duration_since(t) > Duration::from_secs(30))
            {
                if let Some(from) = app.incoming.take() {
                    app.mesh.send_ring_end(from);
                    app.end_call();
                    app.toast("звонок пропущен");
                }
            }
            iced::Task::none()
        }
        Message::MeshEvent(ev) => {
            match ev {
                MeshEvent::Chat { from, chat, text, id } => {
                    // В какой чат легло сообщение: личка мне, lobby или группа.
                    let chat_idx = match &chat {
                        ChatTag::Personal(p) if *p == app.my_id => {
                            app.ensure_chat(ChatId::Dm(from))
                        }
                        // Старая массовая «Общая» — молча дропаем.
                        ChatTag::Group(g) if g == LOBBY_GROUP => return iced::Task::none(),
                        ChatTag::Group(g) => {
                            match app
                                .chats
                                .iter()
                                .position(|c| c.id == ChatId::Group(g.clone()))
                            {
                                Some(i) => i,
                                None => return iced::Task::none(), // чужая группа — молча дропаем
                            }
                        }
                        // Личка кому-то третьему — не наше дело.
                        ChatTag::Personal(_) => return iced::Task::none(),
                    };
                    // Входящие сообщения — через тот же контент-фильтр.
                    if let Some(hit) = illicit::check(&text) {
                        match hit.category {
                            // Откровенный контент — прячем сообщение, пир остаётся.
                            illicit::IllicitCategory::Explicit => {
                                app.chats[chat_idx].lines.push(ChatLine {
                                    who: "система".into(),
                                    ts: now_hhmm(),
                                    system: true,
                                    text: format!(
                                        "сообщение скрыто: откровенный контент (совпадение: «{}»)",
                                        hit.token
                                    ),
                                    mine: false,
                                sent_at: None,
                                msg_id: None,
                                });
                            }
                            // Эксплуатация / товары — жёсткий бан: разрываем соединение.
                            _ => {
                                let name = app
                                    .peers
                                    .get(&from)
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| short_id(from));
                                ban_peer(
                                    app,
                                    from,
                                    &name,
                                    &format!(
                                        "{} (совпадение: «{}»)",
                                        illicit_category_name(hit.category),
                                        hit.token
                                    ),
                                    chat_idx,
                                );
                            }
                        }
                        trim_chat_at(app, chat_idx);
                        return iced::Task::none();
                    }
                    // Мат/оскорбления во входящих — прячем сообщение, пир остаётся
                    // (если не разрешены в меню «⋯»).
                    if !app.allow_profanity {
                        if let Some(token) = profanity::check(&text) {
                            app.chats[chat_idx].lines.push(ChatLine {
                                who: "система".into(),
                                ts: now_hhmm(),
                                system: true,
                                text: format!(
                                    "сообщение скрыто: нецензурная лексика (совпадение: «{}»)",
                                    token
                                ),
                                mine: false,
                            sent_at: None,
                            msg_id: None,
                            });
                            trim_chat_at(app, chat_idx);
                            return iced::Task::none();
                        }
                    }
                    let founder = app.peers.get(&from).map(|p| p.is_founder).unwrap_or(false);
                    let who = app
                        .peers
                        .get(&from)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| short_id(from));
                    let who = if founder { format!("✅ {who}") } else { who };
                    if app.active_chat != chat_idx {
                        app.chats[chat_idx].unread += 1;
                    }
                    // Уведомление: бип + тост на экране.
                    notify_beep(&app.mesh.out_tx);
                    let short_from = app.peer_name(from);
                    app.toast(format!("💬 {} — новое сообщение", short_from));
                    app.chats[chat_idx].lines.push(ChatLine {
                        who,
                        ts: now_hhmm(),
                        system: false,
                        text,
                        mine: false,
                        sent_at: None,
                        msg_id: Some(id),
                    });
                    trim_chat_at(app, chat_idx);
                }
                MeshEvent::Deleted { from, chat, id } => {
                    // Пир удалил своё сообщение — выкинуть нашу копию по id.
                    let chat_idx = match &chat {
                        ChatTag::Personal(p) if *p == app.my_id => {
                            Some(app.ensure_chat(ChatId::Dm(from)))
                        }
                        // Старая массовая «Общая» — дропаем.
                        ChatTag::Group(g) if g == LOBBY_GROUP => None,
                        ChatTag::Group(g) => app
                            .chats
                            .iter()
                            .position(|c| c.id == ChatId::Group(g.clone())),
                        // Личка кому-то третьему — не наше дело.
                        ChatTag::Personal(_) => None,
                    };
                    if let Some(idx) = chat_idx {
                        app.chats[idx]
                            .lines
                            .retain(|l| l.msg_id != Some(id));
                    }
                }
                MeshEvent::PeerJoined {
                    peer_id,
                    name,
                    profile,
                } => {
                    // Программный бан: имперсонация госоргана или запрещённый
                    // контент в имени — разрываем соединение, пира не показываем.
                    if let Some(reason) = name_blocked(&name) {
                        let idx = app.ensure_chat(ChatId::System);
                        ban_peer(app, peer_id, &name, &reason, idx);
                        return iced::Task::none();
                    }
                    app.peers.insert(
                        peer_id,
                        PeerState {
                            name,
                            last_spoke: None,
                            is_founder: false,
                            profile,
                        },
                    );
                }
                MeshEvent::PeerRenamed {
                    peer_id,
                    name,
                    profile,
                } => {
                    // Смена имени проходит тот же фильтр, что и при join:
                    // запрещённое имя (имперсонация, мат) — разрываем соединение.
                    if let Some(reason) = name_blocked(&name) {
                        let idx = app.ensure_chat(ChatId::System);
                        ban_peer(app, peer_id, &name, &reason, idx);
                        return iced::Task::none();
                    }
                    if let Some(ps) = app.peers.get_mut(&peer_id) {
                        if profile.is_some() {
                            ps.profile = profile;
                        }
                        if ps.name != name {
                            let old = std::mem::replace(&mut ps.name, name.clone());
                            let idx = app.ensure_chat(ChatId::System);
                            if let Some(c) = app.chats.get_mut(idx) {
                                c.lines.push(ChatLine {
                                    who: "система".into(),
                                    ts: now_hhmm(),
                                    system: true,
                                    text: format!("@{old} сменил имя на @{name}"),
                                    mine: false,
                                    sent_at: None,
                                    msg_id: None,
                                });
                            }
                            trim_chat_at(app, idx);
                        }
                    }
                }
                MeshEvent::FounderVouch { peer_id } => {
                    if let Some(ps) = app.peers.get_mut(&peer_id) {
                        ps.is_founder = true;
                    }
                }
                MeshEvent::PeerLeft { peer_id } => {
                    app.peers.remove(&peer_id);
                }
                MeshEvent::Voice { from } => {
                    if let Some(ps) = app.peers.get_mut(&from) {
                        ps.last_spoke = Some(Instant::now());
                    }
                }
                MeshEvent::Ring { from } => {
                    // Входящий звонок: если заняты — вежливо сбрасываем.
                    if app.incoming.is_some() || app.calling.is_some() || app.call.is_some() {
                        let mut inc = app.mesh.incoming.lock().unwrap();
                        if *inc == Some(from) {
                            *inc = None;
                        }
                        drop(inc);
                        app.mesh.send_ring_end(from);
                        return iced::Task::none();
                    }
                    app.incoming = Some(from);
                    app.ring_since = Some(Instant::now());
                    // Рингтон: отдельный std-поток, слушает mesh.incoming.
                    spawn_ringtone(app.mesh.out_tx.clone(), app.mesh.incoming.clone());
                    let name = app.peer_name(from);
                    app.toast(format!("📞 входящий звонок от {}", name));
                }
                MeshEvent::RingAck { from } => {
                    // Ответ на наш звонок — соединяемся.
                    if app.calling == Some(from) {
                        app.calling = None;
                        app.call = Some(from);
                        // Во время звонка микрофон сам включается (без персиста).
                        app.muted_before_call = Some(app.muted);
                        app.muted = false;
                        app.mesh.mute.store(false, Ordering::Relaxed);
                        app.open_chat(ChatId::Dm(from));
                        app.screen = Screen::Chat;
                        app.qr_open = false;
                        app.qr_data = None;
                        app.invite = None;
                    } else {
                        // Устаревший ack (звонок отменён/занят) — чистим mesh.
                        let mut call = app.mesh.call.lock().unwrap();
                        if *call == Some(from) {
                            *call = None;
                        }
                    }
                }
                MeshEvent::RingEnd { from } => {
                    // Отклонён/завершён/пир ушёл — если это был наш звонок.
                    if app.incoming == Some(from) || app.calling == Some(from) || app.call == Some(from) {
                        app.end_call();
                        let name = app.peer_name(from);
                        app.toast(format!("📞 звонок с {} завершён", name));
                    }
                }
                MeshEvent::MicLevel(level) => {
                    if !app.muted {
                        app.mic_level = level;
                    }
                }
            }
            iced::Task::none()
        }
    }
}

fn trim_chat(app: &mut App) {
    trim_chat_at(app, app.active_chat);
}

fn trim_chat_at(app: &mut App, idx: usize) {
    if let Some(c) = app.chats.get_mut(idx) {
        if c.lines.len() > CHAT_HISTORY_MAX {
            c.lines.drain(..c.lines.len() - CHAT_HISTORY_MAX);
        }
    }
}

/// Программный бан пира: метим забаненным, рвём соединения, пишем в указанный чат.
/// Возвращает true, если бан первый (чтобы не спамить чат при переподключениях).
fn ban_peer(app: &mut App, peer_id: PeerId, name: &str, reason: &str, chat_idx: usize) -> bool {
    let first_time = app.banned.insert(peer_id);
    if first_time {
        let idx = chat_idx.min(app.chats.len().saturating_sub(1));
        if let Some(c) = app.chats.get_mut(idx) {
            c.lines.push(ChatLine {
                who: "система".into(),
                ts: now_hhmm(),
                system: true,
                text: format!("заблокирован аккаунт «{name}»: {reason}"),
                mine: false,
            sent_at: None,
            msg_id: None,
            });
        }
        trim_chat_at(app, idx);
    }
    let conns: Vec<Arc<Connection>> = app
        .mesh
        .conns
        .lock()
        .unwrap()
        .get(&peer_id)
        .cloned()
        .unwrap_or_default();
    for conn in &conns {
        let _ = conn.close(1u32.into(), b"policy violation");
        drop_conn(&app.mesh, peer_id, conn);
    }
    first_time
}

/// Своё имя под запретом (имперсонация госоргана, запрещённый контент,
/// нецензурная или оскорбительная лексика)? Возвращает причину.
/// Другие клиенты такое имя всё равно отключат.
fn name_blocked(name: &str) -> Option<String> {
    if let Some(token) = govban::is_gov_impersonation(name) {
        return Some(format!("имперсонация госоргана (совпадение: «{token}»)"));
    }
    if let Some(hit) = illicit::check(name) {
        return Some(format!(
            "{} (совпадение: «{}»)",
            illicit_category_name(hit.category),
            hit.token
        ));
    }
    if let Some(token) = profanity::check(name) {
        return Some(format!("нецензурный или оскорбительный ник (совпадение: «{token}»)"));
    }
    None
}

fn illicit_category_name(c: illicit::IllicitCategory) -> &'static str {
    match c {
        illicit::IllicitCategory::Exploitation => "эксплуатация (детский контент / торговля людьми)",
        illicit::IllicitCategory::Goods => "незаконные товары (наркотики / оружие)",
        illicit::IllicitCategory::Explicit => "откровенный контент",
    }
}

fn subscription(_app: &App) -> iced::Subscription<Message> {
    iced::Subscription::batch([
        iced::Subscription::run(|| {
            use tokio_stream::StreamExt;
            BroadcastStream::new(EVENTS.get().unwrap().subscribe())
                .filter_map(|r| r.ok())
                .map(Message::MeshEvent)
        }),
        iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick),
        {
            use iced::keyboard::{Event as KeyboardEvent, Key, Modifiers};
            iced::keyboard::listen().filter_map(|event| {
                if let KeyboardEvent::KeyPressed { key, modifiers, .. } = event {
                    if modifiers.contains(Modifiers::CTRL) {
                        if let Key::Character(c) = key {
                            match c.as_str() {
                                "+" | "=" => return Some(Message::ScaleUp),
                                "-" | "_" => return Some(Message::ScaleDown),
                                "0" => return Some(Message::ScaleReset),
                                _ => {}
                            }
                        }
                    }
                }
                None
            })
        },
    ])
}

// ─────────────── палитра ───────────────

const C_BG: Color = Color::from_rgb(0.10, 0.11, 0.13);
const C_PANEL: Color = Color::from_rgb(0.12, 0.13, 0.16);
const C_CARD: Color = Color::from_rgb(0.13, 0.14, 0.17);
const C_PROFILE: Color = Color::from_rgb(0.15, 0.16, 0.20);
const C_MINE: Color = Color::from_rgb(0.17, 0.28, 0.45);
const C_THEIRS: Color = Color::from_rgb(0.20, 0.21, 0.25);
const C_TEXT: Color = Color::from_rgb(0.85, 0.87, 0.88);
const C_MUTED: Color = Color::from_rgb(0.55, 0.55, 0.60);
const C_HEAD: Color = Color::from_rgb(0.68, 0.72, 0.80);
const C_PRIMARY: Color = Color::from_rgb(0.33, 0.52, 0.93);
const C_BORDER: Color = Color::from_rgb(0.22, 0.24, 0.29);
const C_SUCCESS: Color = Color::from_rgb(0.35, 0.80, 0.50);
const C_WARNING: Color = Color::from_rgb(0.95, 0.75, 0.40);
const C_DANGER: Color = Color::from_rgb(0.90, 0.40, 0.40);

fn px(v: f32, s: f32) -> Pixels {
    Pixels(v * s)
}

// ─────────────── кнопки и секции ───────────────

fn nav_button(label: &str, active: bool, msg: Message, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(14.0, s)))
        .width(Fill)
        .padding(10.0 * s)
        .style(move |_theme, status: button::Status| {
            let (bg, fg) = match status {
                button::Status::Hovered => (Some(Background::Color(C_CARD)), C_TEXT),
                button::Status::Pressed => (Some(Background::Color(C_CARD)), C_TEXT),
                button::Status::Disabled => (None, C_MUTED),
                button::Status::Active => {
                    if active {
                        (Some(Background::Color(C_MINE)), C_TEXT)
                    } else {
                        (None, C_MUTED)
                    }
                }
            };
            button::Style {
                background: bg,
                text_color: fg,
                border: Border::default().rounded(8.0 * s),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

fn primary_button(label: &str, msg: Option<Message>, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(13.0, s)).color(C_TEXT))
        .padding(8.0 * s)
        .style(move |_theme, status: button::Status| {
            let (background, text_color) = match status {
                button::Status::Disabled => (
                    Some(Background::Color(Color::from_rgb(0.22, 0.24, 0.29))),
                    C_MUTED,
                ),
                button::Status::Hovered => (
                    Some(Background::Color(Color::from_rgb(0.40, 0.58, 0.96))),
                    C_TEXT,
                ),
                button::Status::Pressed => (
                    Some(Background::Color(Color::from_rgb(0.28, 0.45, 0.80))),
                    C_TEXT,
                ),
                button::Status::Active => (Some(Background::Color(C_PRIMARY)), C_TEXT),
            };
            button::Style {
                background,
                text_color,
                border: Border::default().rounded(8.0 * s),
                ..Default::default()
            }
        })
        .on_press_maybe(msg)
        .into()
}

fn ghost_button(label: &str, msg: Message, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(13.0, s)).color(C_TEXT))
        .padding(8.0 * s)
        .style(move |_theme, status: button::Status| {
            let background = match status {
                button::Status::Hovered => Some(Background::Color(C_CARD)),
                button::Status::Pressed => Some(Background::Color(C_CARD)),
                _ => None,
            };
            button::Style {
                background,
                text_color: C_TEXT,
                border: Border::default().rounded(8.0 * s).color(C_BORDER).width(px(1.0, s)),
                ..Default::default()
            }
        })
        .on_press(msg)
        .into()
}

/// Кнопка для белой QR-панели: тёмный текст, светлый фон.
fn copy_link_button(label: &str, s: f32) -> Element<'static, Message> {
    button(text(label.to_string()).size(px(12.0, s)).color(Color::from_rgb(0.15, 0.15, 0.20)))
        .padding(8.0 * s)
        .style(move |_theme: &Theme, status: button::Status| button::Style {
            background: Some(Background::Color(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    Color::from_rgb(0.88, 0.88, 0.92)
                } else {
                    Color::from_rgb(0.97, 0.97, 0.98)
                },
            )),
            text_color: Color::from_rgb(0.15, 0.15, 0.20),
            border: Border::default()
                .rounded(8.0 * s)
                .color(Color::from_rgb(0.70, 0.70, 0.76))
                .width(px(1.0, s)),
            ..Default::default()
        })
        .on_press(Message::CopyInvite)
        .into()
}

fn subtle_rule(s: f32) -> Element<'static, Message> {
    rule::horizontal(px(1.0, s))
        .style(move |_theme| rule::Style {
            color: C_BORDER,
            radius: iced::border::Radius::default(),
            fill_mode: rule::FillMode::Full,
            snap: false,
        })
        .into()
}

fn section<'a>(title: &str, s: f32, body: Element<'a, Message>) -> Element<'a, Message> {
    container(
        column![text(title.to_string()).size(px(15.0, s)).color(C_TEXT), subtle_rule(s), body]
            .spacing(px(10.0, s))
            .width(Fill),
    )
    .padding(14.0 * s)
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_CARD)),
        border: Border::default().rounded(12.0 * s).color(C_BORDER),
        ..Default::default()
    })
    .into()
}

// ─────────────── чат ───────────────

fn chat_line(line: &ChatLine, idx: usize, s: f32) -> Element<'static, Message> {
    if line.system {
        return row![
            space::horizontal(),
            text(format!("· {} ·", line.text)).size(px(12.0, s)).color(C_MUTED),
            space::horizontal(),
        ]
        .spacing(px(6.0, s))
        .width(Fill)
        .align_y(Alignment::Center)
        .into();
    }

    let who = line.who.clone();
    let ts = line.ts.clone();
    let body = line.text.clone();
    let mine = line.mine;

    let bubble: Element<'static, Message> = container(
        Column::from_vec(vec![
            text(format!("{} · {}", who, ts))
                .size(px(11.0, s))
                .color(C_HEAD)
                .into(),
            // Без width(Fill): колонка shrink — берёт полную ширину текста,
            // контейнер обрезать по max_width и переносить длинное сообщение.
            text(body).size(px(14.0, s)).color(C_TEXT).into(),
        ])
        .spacing(px(2.0, s)),
    )
    .padding(9.0 * s)
    .max_width(px(460.0, s))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(if mine { C_MINE } else { C_THEIRS })),
        border: Border::default().rounded(12.0 * s).color(C_BORDER),
        ..Default::default()
    })
    .into();

    // Удаление доступно только своим сообщениям в первые 60 секунд.
    let can_delete = mine
        && line.msg_id.is_some()
        && line
            .sent_at
            .map(|t| t.elapsed() < Duration::from_secs(60))
            .unwrap_or(false);

    if mine {
        let mut cells: Vec<Element<'static, Message>> = Vec::new();
        if can_delete {
            cells.push(
                button(text("🗑").size(px(13.0, s)).color(C_DANGER))
                    .style(move |_theme: &Theme, status: button::Status| button::Style {
                        background: match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                Some(Background::Color(C_CARD))
                            }
                            _ => None,
                        },
                        text_color: C_DANGER,
                        border: Border::default().rounded(8.0 * s),
                        ..Default::default()
                    })
                    .on_press(Message::DeleteLine(idx))
                    .into(),
            );
        }
        cells.push(space::horizontal().into());
        cells.push(bubble);
        Row::from_vec(cells)
            .spacing(px(6.0, s))
            .width(Fill)
            .align_y(Alignment::End)
            .into()
    } else {
        row![bubble, space::horizontal()]
            .spacing(px(6.0, s))
            .width(Fill)
            .align_y(Alignment::End)
            .into()
    }
}

fn chat_screen(app: &App, s: f32) -> Element<'_, Message> {
    let title = app.chat_title(&app.chats[app.active_chat].id);
    // QR-приглашение есть у лички и групп; у системного лога смысла нет.
    let qr_btn = if app.chats[app.active_chat].id.has_qr() {
        ghost_button(
            if app.qr_open {
                "Скрыть"
            } else {
                "Приглашение"
            },
            Message::ToggleQr,
            s,
        )
    } else {
        space::horizontal().into()
    };
    // 📞 — только в личке и когда звонок не идёт.
    let call_btn: Element<'_, Message> = match &app.chats[app.active_chat].id {
        ChatId::Dm(p) if app.call.is_none() && app.calling.is_none() && app.incoming.is_none() => {
            ghost_button("📞", Message::CallPeer(*p), s)
        }
        _ => space::horizontal().into(),
    };
    let header = row![
        text(title).size(px(16.0, s)).color(C_HEAD).width(Fill),
        qr_btn,
        call_btn,
        ghost_button("⋯", Message::ToggleMenu, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    // Скрытое подменю «⋯»: переименование + тумблеры живут здесь.
    let menu: Option<Element<'_, Message>> = if app.menu_open {
        let mut items: Vec<Element<'static, Message>> = Vec::new();
        // Переименовать можно личку и группу; у системного лога — нет.
        if app.chats[app.active_chat].id.key().is_some() {
            items.push(ghost_button("Переименовать чат", Message::OpenRename, s).into());
            // Удалить чат — только локально; пир продолжит писать, чат вернётся.
            items.push(
                button(text("Удалить чат".to_string()).size(px(13.0, s)).color(C_DANGER))
                    .padding(8.0 * s)
                    .style(move |_theme: &Theme, status: button::Status| {
                        let background = match status {
                            button::Status::Hovered => {
                                Some(Background::Color(Color::from_rgb(0.35, 0.18, 0.18)))
                            }
                            button::Status::Pressed => {
                                Some(Background::Color(Color::from_rgb(0.30, 0.15, 0.15)))
                            }
                            _ => None,
                        };
                        button::Style {
                            background,
                            text_color: C_DANGER,
                            border: Border::default().rounded(8.0 * s).color(C_BORDER).width(px(1.0, s)),
                            ..Default::default()
                        }
                    })
                    .on_press(Message::DeleteChat)
                    .into(),
            );
        }
        items.push(
            row![
                toggler(app.allow_profanity).on_toggle(|_| Message::ToggleProfanity),
                text(if app.allow_profanity {
                    "Нецензурная лексика: разрешена"
                } else {
                    "Нецензурная лексика: скрыта"
                })
                .size(px(13.0, s))
                .color(C_TEXT),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            row![
                toggler(app.allow_links).on_toggle(|_| Message::ToggleLinks),
                text(if app.allow_links {
                    "Ссылки: разрешены"
                } else {
                    "Ссылки: заблокированы"
                })
                .size(px(13.0, s))
                .color(C_TEXT),
            ]
            .spacing(px(10.0, s))
            .align_y(Alignment::Center)
            .into(),
        );
        items.push(
            text("Фильтр запрещённого контента включён всегда и не отключается.")
                .size(px(11.0, s))
                .color(C_MUTED)
                .into(),
        );
        Some(
            container(Column::from_vec(items).spacing(px(8.0, s)).width(Fill))
                .padding(10.0 * s)
                .width(Fill)
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(C_CARD)),
                    border: Border::default().rounded(8.0 * s).color(C_BORDER),
                    ..Default::default()
                })
                .into(),
        )
    } else {
        None
    };

    // Инлайн-переименование: поле + сохранить/отмена (открывается из «⋯»).
    let rename_row: Option<Element<'_, Message>> = if app.rename_open {
        Some(
            container(
                row![
                    text_input("Название чата…", &app.rename_draft)
                        .on_input(Message::RenameChanged)
                        .on_submit(Message::SaveRename)
                        .width(Fill),
                    ghost_button("Сохранить", Message::SaveRename, s),
                    ghost_button("Отмена", Message::CancelRename, s),
                ]
                .spacing(px(8.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default().rounded(8.0 * s).color(C_BORDER),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    let lines: Vec<Element<'static, Message>> = app
        .chats[app.active_chat]
        .lines
        .iter()
        .enumerate()
        .map(|(idx, line)| chat_line(line, idx, s))
        .collect();
    let chat = scrollable(Column::from_vec(lines).spacing(px(6.0, s)).width(Fill))
        .width(Fill)
        .height(Fill)
        .anchor_bottom();

    // QR-панель: код + ссылка-приглашение на белом фоне, чтобы телефон
    // отсканировал или человек скопировал ссылку.
    let qr_panel: Option<Element<'_, Message>> =
        match (&app.qr_data, app.qr_open, app.invite.clone()) {
            (Some(data), true, Some(link)) => {
                // Длинная ссылка (с сертификатом) — QR плотнее:меньшим клетки.
                let cell = if link.len() > 300 { 2.0 } else { 4.0 };
                // Полный link не влезает в панель — показываем превью,
                // копируется всегда полный link (кнопка ниже).
                let preview = if link.len() > 110 {
                    format!("{}…", &link[..110])
                } else {
                    link.clone()
                };
                let caption = if app.chats[app.active_chat].id.has_qr() {
                    "QR или ссылка-приглашение — отправь собеседнику:".to_string()
                } else {
                    String::new()
                };
                Some(
                    container(
                        column![
                            qr_code(data)
                                .cell_size(px(cell, s))
                                .style(|_: &Theme| qr_code::Style {
                                    cell: Color::BLACK,
                                    background: Color::WHITE,
                                }),
                            text(caption)
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.35, 0.35, 0.40)),
                            text(preview)
                                .size(px(11.0, s))
                                .color(Color::from_rgb(0.25, 0.25, 0.30))
                                .width(Fill),
                            copy_link_button("Копировать ссылку", s),
                        ]
                        .spacing(px(6.0, s))
                        .align_x(Alignment::Center)
                        .width(Fill),
                    )
                    .padding(12.0 * s)
                    .width(Fill)
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(Color::WHITE)),
                        border: Border::default().rounded(10.0 * s),
                        ..Default::default()
                    })
                    .into(),
                )
            }
            _ => None,
        };

    let input_row = row![
        text_input("Написать сообщение…", &app.input)
            .on_input(Message::InputChanged)
            .on_submit(Message::Send)
            .width(Fill),
        primary_button(
            "Отправить",
            if app.input.trim().is_empty() {
                None
            } else {
                Some(Message::Send)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let mut body = column![header].spacing(px(8.0, s)).width(Fill).height(Fill);
    if let Some(m) = menu {
        body = body.push(m);
    }
    if let Some(r) = rename_row {
        body = body.push(r);
    }
    body = body.push(chat);
    if let Some(q) = qr_panel {
        body = body.push(q);
    }
    // Системный лог — только чтение, поля ввода нет.
    if app.chats[app.active_chat].id.has_qr() {
        body = body.push(input_row);
    } else {
        body = body.push(
            text("системный лог — только чтение")
                .size(px(11.0, s))
                .color(C_MUTED),
        );
    }

    container(body.padding(14.0 * s).width(Fill).height(Fill)).into()
}

// ─────────────── пир-строка ───────────────

/// Строка чата в списке: название + бейдж непрочитанного, клик открывает чат.
fn chat_row(title: &str, unread: u32, active: bool, idx: usize, s: f32) -> Element<'static, Message> {
    let badge = if unread > 0 { format!(" · {}", unread) } else { String::new() };
    let label = format!("{} {}{}", if active { "●" } else { "○" }, title, badge);
    button(
        text(label).size(px(13.0, s)).color(C_TEXT).width(Fill),
    )
    .padding(7.0 * s)
    .width(Fill)
    .on_press(Message::OpenChat(idx))
    .style(move |_theme, status: button::Status| button::Style {
        background: Some(Background::Color(if status == button::Status::Pressed {
            C_PROFILE
        } else {
            C_CARD
        })),
        text_color: if active { C_TEXT } else { C_MUTED },
        border: Border::default()
            .rounded(8.0 * s)
            .color(if active { C_PRIMARY } else { C_BORDER }),
        ..Default::default()
    })
    .into()
}

/// Строка пира: кликабельная — открывает личку с этим пиром.
fn peer_row(ps: &PeerState, id: PeerId, dup: bool, s: f32) -> Element<'static, Message> {
    let speaking = ps.last_spoke.is_some();
    let mut name = if ps.is_founder {
        format!("✅ {}", ps.name)
    } else {
        ps.name.clone()
    };
    if dup {
        // Имя не уникально в сети — показываем короткий id, чтобы отличать.
        name = format!("{name} ({})", short_id(id));
    }
    // Публичный профиль (имя/фамилия/телефон) — второй строкой под ником.
    let profile_line = ps.profile.as_ref().and_then(|p| {
        let full = format!("{} {}", p.first, p.last).trim().to_string();
        let phone = p.phone.trim();
        let mut parts = Vec::new();
        if !full.is_empty() {
            parts.push(full);
        }
        if !phone.is_empty() {
            parts.push(phone.to_string());
        }
        if parts.is_empty() {
            None
        } else {
            Some(
                text(parts.join(" · "))
                    .size(px(11.0, s))
                    .color(C_MUTED)
                    .width(Fill),
            )
        }
    });
    let content = match profile_line {
        Some(p) => column![
            row![
                text(if speaking { "●" } else { "○" })
                    .size(px(12.0, s))
                    .color(if speaking { C_SUCCESS } else { C_MUTED }),
                text(name).size(px(13.0, s)).color(C_TEXT).width(Fill),
            ]
            .spacing(px(8.0, s))
            .width(Fill)
            .align_y(Alignment::Center),
            p,
        ]
        .spacing(px(2.0, s))
        .width(Fill),
        None => column![
            row![
                text(if speaking { "●" } else { "○" })
                    .size(px(12.0, s))
                    .color(if speaking { C_SUCCESS } else { C_MUTED }),
                text(name).size(px(13.0, s)).color(C_TEXT).width(Fill),
            ]
            .spacing(px(8.0, s))
            .width(Fill)
            .align_y(Alignment::Center),
        ]
        .spacing(px(2.0, s))
        .width(Fill),
    };
    button(content)
        .padding(7.0 * s)
        .width(Fill)
        .on_press(Message::OpenDm(id))
    .style(move |_theme, status: button::Status| button::Style {
        background: Some(Background::Color(if status == button::Status::Hovered {
            C_PROFILE
        } else {
            C_CARD
        })),
        text_color: C_TEXT,
        border: Border::default().rounded(8.0 * s).color(C_BORDER),
        ..Default::default()
    })
    .into()
}

// ─────────────── настройки ───────────────

fn settings_screen(app: &App, s: f32) -> Element<'_, Message> {
    // Профиль
    let name_row = row![
        text_input("Твой ник…", &app.name_draft)
            .on_input(Message::NameChanged)
            .on_submit(Message::SaveName)
            .width(Fill),
        primary_button(
            "Сохранить",
            if app.name_draft.trim().is_empty() {
                None
            } else {
                Some(Message::SaveName)
            },
            s,
        ),
        ghost_button("Копировать ник", Message::CopyName, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    // Публичный профиль: имя/фамилия/телефон — ходят в Hello всем онлайн.
    let profile_fields = row![
        text_input("Имя…", &app.first_draft)
            .on_input(Message::FirstChanged)
            .width(Fill),
        text_input("Фамилия…", &app.last_draft)
            .on_input(Message::LastChanged)
            .width(Fill),
        text_input("Телефон…", &app.phone_draft)
            .on_input(Message::PhoneChanged)
            .width(Fill),
        ghost_button("Сохранить профиль", Message::SaveProfile, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    let peerid = app.my_id.to_hex();
    let id_row = row![
        text(format!(
            "#{} · {}…{}",
            short_id(app.my_id),
            &peerid[..8],
            &peerid[peerid.len() - 8..]
        ))
        .size(px(12.0, s))
        .color(C_MUTED)
        .width(Fill),
        ghost_button("Копировать ID", Message::CopyPeerId, s),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    // Основатель: creator.key даёт ✅-галочку при подключении.
    let founder_row = if app.my_founder {
        row![
            text("Ты основатель ✅ — галочка у твоего имени")
                .size(px(13.0, s))
                .color(C_SUCCESS)
                .width(Fill),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
    } else {
        row![
            text("Ключ основателя выдаёт ✅-галочку при подключении")
                .size(px(13.0, s))
                .color(C_MUTED)
                .width(Fill),
            ghost_button("Создать ключ ✅", Message::CreateFounderKey, s),
        ]
        .spacing(px(8.0, s))
        .align_y(Alignment::Center)
    };

    let profile = section(
        "Профиль",
        s,
        column![name_row, profile_fields, id_row, founder_row]
            .spacing(px(8.0, s))
            .width(Fill)
            .into(),
    );

    // Приглашения: мой адрес для ссылок-приглашений
    let addr_row = row![
        text_input("Мой адрес (host:port)…", &app.my_addr_draft)
            .on_input(Message::MyAddrChanged)
            .on_submit(Message::MyAddrSave)
            .width(Fill),
        primary_button(
            "Сохранить",
            if app.my_addr_draft.trim().is_empty() {
                None
            } else {
                Some(Message::MyAddrSave)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let invites = section(
        "Приглашения",
        s,
        column![
            addr_row,
            text("Публичный адрес (IP или домен + порт QUIC, например 1.2.3.4:443) подставится в QR и ссылки-приглашения — по ним тебя найдут вне LAN. Без адреса работа только в локальной сети.")
                .size(px(12.0, s))
                .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // DHT: поиск пиров в интернете. Включается один раз за сессию
    // (кнопка), флаг запоминается в dht_on.txt — следующий старт сразу с DHT.
    let dht_row = row![
        text_input("Bootstrap-узел (host:port)…", &app.dht_boot_draft)
            .on_input(Message::DhtBootChanged)
            .on_submit(Message::ToggleDht)
            .width(Fill),
        primary_button(
            if app.dht_on { "DHT включён" } else { "Включить DHT" },
            if app.dht_on { None } else { Some(Message::ToggleDht) },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let dht = section(
        "DHT (глобальный поиск)",
        s,
        column![
            dht_row,
            text(if app.dht_on {
                "DHT работает — пиры ищутся в интернете. Выключить обратно можно только перезапуском приложения."
            } else {
                "Распределённый поиск пиров вне локальной сети. Укажи адрес bootstrap-узла (host:port, порт DHT — 4434 по умолчанию) и включи. Нужен открытый UDP-порт 4434 у тебя (или укажи свой в CLI --dht-port)."
            })
            .size(px(12.0, s))
            .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // Аудио
    let mic_pick = row![
        text("Микрофон").size(px(13.0, s)).color(C_MUTED),
        pick_list(
            app.mic_devices.clone(),
            Some(app.mic_selected.clone()),
            Message::MicDevice,
        )
        .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let spk_pick = row![
        text("Динамики").size(px(13.0, s)).color(C_MUTED),
        pick_list(
            app.spk_devices.clone(),
            Some(app.spk_selected.clone()),
            Message::SpkDevice,
        )
        .width(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let audio = section(
        "Аудио",
        s,
        column![mic_pick, spk_pick].spacing(px(8.0, s)).width(Fill).into(),
    );

    // Чат-фильтры переехали в подменю «⋯» в шапке чата.

    // Основатель выдаёт ✅ конкретным пирам (только если мы основатель).
    let vouch = if app.my_founder {
        let mut vp: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
        vp.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
        let rows: Vec<Element<'static, Message>> = if vp.is_empty() {
            vec![
                text("Никого нет — некому выдать ✅")
                    .size(px(12.0, s))
                    .color(C_MUTED)
                    .into(),
            ]
        } else {
            vp.iter()
                .map(|(pid, ps)| {
                    let name = if ps.is_founder {
                        format!("✅ {}", ps.name)
                    } else {
                        ps.name.clone()
                    };
                    row![
                        text(name).size(px(13.0, s)).color(C_TEXT).width(Fill),
                        primary_button(
                            if ps.is_founder {
                                "Галочка есть"
                            } else {
                                "Выдать ✅"
                            },
                            if ps.is_founder {
                                None
                            } else {
                                Some(Message::VouchPeer(**pid))
                            },
                            s,
                        ),
                    ]
                    .spacing(px(8.0, s))
                    .align_y(Alignment::Center)
                    .into()
                })
                .collect()
        };
        Some(
            section(
                "Поручительства",
                s,
                Column::from_vec(rows).spacing(px(6.0, s)).width(Fill).into(),
            ),
        )
    } else {
        None
    };

    // Масштаб
    let scale_row = row![
        ghost_button("−", Message::ScaleDown, s),
        slider(0.75f32..=2.0, app.ui_scale, Message::ScaleSet)
            .width(Fill)
            .step(0.05_f32),
        ghost_button("+", Message::ScaleUp, s),
        ghost_button("Сброс", Message::ScaleReset, s),
        text(format!("{}%", (app.ui_scale * 100.0).round() as i32))
            .size(px(13.0, s))
            .color(C_MUTED),
    ]
    .spacing(px(10.0, s))
    .align_y(Alignment::Center);
    let scale = section(
        "Масштаб интерфейса",
        s,
        column![
            scale_row,
            text("Горячие клавиши: Ctrl + · Ctrl − · Ctrl 0")
                .size(px(12.0, s))
                .color(C_MUTED),
        ]
        .spacing(px(8.0, s))
        .width(Fill)
        .into(),
    );

    // Резервная копия
    let rec_row1 = row![
        text_input("Козырёк восстановления…", &app.recover_pass)
            .on_input(Message::RecoverPassChanged)
            .secure(true)
            .width(Fill),
        primary_button(
            "Экспорт",
            if app.recover_pass.trim().is_empty() {
                None
            } else {
                Some(Message::ExportRecovery)
            },
            s,
        ),
        primary_button(
            "Импорт",
            if app.recover_code.trim().is_empty() || app.recover_pass.trim().is_empty() {
                None
            } else {
                Some(Message::ImportRecovery)
            },
            s,
        ),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);
    let rec_row2 = row![
        text_input("mc1:… (код восстановления)", &app.recover_code)
            .on_input(Message::RecoverCodeChanged)
            .width(Fill),
    ]
    .spacing(px(8.0, s));
    let recovery = section(
        "Резервная копия",
        s,
        column![rec_row1, rec_row2].spacing(px(8.0, s)).width(Fill).into(),
    );

    let mut sections: Vec<Element<Message>> = vec![profile, invites, dht, audio];
    if let Some(v) = vouch {
        sections.push(v);
    }
    sections.push(scale);
    sections.push(recovery);
    let body = Column::from_vec(sections).spacing(px(14.0, s)).width(Fill);
    scrollable(body).width(Fill).height(Fill).into()
}

// ─────────────── сайдбар + view ───────────────

fn sidebar(app: &App, s: f32) -> Element<'_, Message> {
    let profile_card = container(
        column![
            text(format!("{}@{}", if app.my_founder { "✅ " } else { "" }, app.my_name))
                .size(px(16.0, s))
                .color(C_TEXT),
            text(format!("#{} · P2P mesh, без серверов", short_id(app.my_id)))
                .size(px(12.0, s))
                .color(C_PRIMARY),
        ]
        .spacing(px(3.0, s))
        .width(Fill),
    )
    .padding(12.0 * s)
    .width(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PROFILE)),
        border: Border::default().rounded(10.0 * s).color(C_BORDER),
        ..Default::default()
    });

    let nav_chat = nav_button(
        "  💬  Чат",
        app.screen == Screen::Chat,
        Message::SwitchScreen(Screen::Chat),
        s,
    );
    let nav_settings = nav_button(
        "  ⚙  Настройки",
        app.screen == Screen::Settings,
        Message::SwitchScreen(Screen::Settings),
        s,
    );

    // Поиск: фильтрует и пиров (ник/имя/фамилия/телефон/короткий id),
    // и чаты (название). Пустой запрос — показываем всё.
    let q = app.search_query.trim().to_lowercase();
    let search_row = row![
        text_input("Поиск: имя, телефон, чат…", &app.search_query)
            .on_input(Message::SearchChanged)
            .width(Fill),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);

    let mut peers: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
    if !q.is_empty() {
        peers.retain(|(pid, ps)| {
            let mut hay = ps.name.to_lowercase();
            hay.push(' ');
            if let Some(p) = &ps.profile {
                hay.push_str(&p.first.to_lowercase());
                hay.push(' ');
                hay.push_str(&p.last.to_lowercase());
                hay.push(' ');
                hay.push_str(&p.phone.to_lowercase());
            }
            hay.contains(q.as_str()) || short_id(**pid).to_lowercase().contains(q.as_str())
        });
    }
    peers.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
    let peer_rows: Vec<Element<'static, Message>> = if peers.is_empty() {
        vec![text(if q.is_empty() {
            "Никого нет — ждём пиров…"
        } else {
            "Никого не найдено"
        })
        .size(px(13.0, s))
        .color(C_MUTED)
        .into()]
    } else {
        // Двойники: два пира с одинаковым ником — помечаем коротким id,
        // чтобы нельзя было «встать» на чужое имя и притворяться тобой.
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, ps) in peers.iter() {
            *counts.entry(ps.name.to_lowercase()).or_default() += 1;
        }
        peers
            .iter()
            .map(|(pid, ps)| {
                let dup = counts.get(&ps.name.to_lowercase()).copied().unwrap_or(0) > 1;
                peer_row(ps, **pid, dup, s)
            })
            .collect()
    };
    let peer_count = peers.len();
    let peer_list =
        scrollable(Column::from_vec(peer_rows).spacing(px(4.0, s)).width(Fill))
            .width(Fill)
            .height(Fill);

    // Список чатов: системный лог, лички, группы + создание/вход в группу.
    // Поиск фильтрует по названию (индексы сохраняются — OpenChat работает).
    let chat_rows: Vec<Element<'static, Message>> = {
        let rows: Vec<Element<'static, Message>> = app
            .chats
            .iter()
            .enumerate()
            .filter(|(_, c)| q.is_empty() || app.chat_title(&c.id).to_lowercase().contains(q.as_str()))
            .map(|(i, c)| chat_row(&app.chat_title(&c.id), c.unread, i == app.active_chat, i, s))
            .collect();
        if rows.is_empty() {
            vec![text("Чатов не найдено")
                .size(px(13.0, s))
                .color(C_MUTED)
                .into()]
        } else {
            rows
        }
    };
    let chat_list = scrollable(Column::from_vec(chat_rows).spacing(px(4.0, s)).width(Fill))
        .width(Fill)
        .height(Fill);
    let group_row = row![
        text_input("Код группы…", &app.group_code)
            .on_input(Message::GroupCodeChanged)
            .width(Fill),
        ghost_button("Войти", Message::JoinGroup, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);
    let connect_row = row![
        text_input("Ссылка приглашения (meshcall:…)", &app.connect_draft)
            .on_input(Message::ConnectChanged)
            .on_submit(Message::ConnectInvite)
            .width(Fill),
        ghost_button("Подключить", Message::ConnectInvite, s),
    ]
    .spacing(px(6.0, s))
    .align_y(Alignment::Center);

    let mic_row = row![
        text("Микрофон").size(px(12.0, s)).color(C_MUTED),
        toggler(!app.muted).on_toggle(|_| Message::ToggleMic),
        progress_bar(0.0..=1.0, (app.mic_level * 5.0).clamp(0.0, 1.0)).length(Fill),
    ]
    .spacing(px(8.0, s))
    .align_y(Alignment::Center);

    container(
        column![
            profile_card,
            nav_chat,
            nav_settings,
            subtle_rule(s),
            search_row,
            text("Чаты").size(px(12.0, s)).color(C_MUTED),
            chat_list,
            Column::from_vec(vec![
                ghost_button("+ Создать группу", Message::CreateGroup, s),
                group_row.into(),
                connect_row.into(),
            ])
            .spacing(px(6.0, s))
            .width(Fill),
            subtle_rule(s),
            text(format!("Участники · {}", peer_count))
                .size(px(12.0, s))
                .color(C_MUTED),
            peer_list,
            mic_row,
        ]
        .spacing(px(10.0, s))
        .padding(12.0 * s)
        .width(Fill)
        .height(Fill),
    )
    .width(px(250.0, s))
    .height(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_PANEL)),
        border: Border::default().width(px(1.0, s)).color(C_BORDER),
        ..Default::default()
    })
    .into()
}

fn view(app: &App) -> Element<'_, Message> {
    let s = app.ui_scale;
    let main = match app.screen {
        Screen::Chat => chat_screen(app, s),
        Screen::Settings => settings_screen(app, s),
    };

    // Баннер звонка: входящий / исходящий / активный.
    let banner: Option<Element<'_, Message>> = if let Some(from) = app.incoming {
        let name = app.peer_name(from);
        Some(
            container(
                row![
                    text(format!("📞 Входящий звонок: {}", name)).size(px(13.0, s)).color(C_TEXT),
                    primary_button("Ответить", Some(Message::AnswerCall), s),
                    ghost_button("Отклонить", Message::DeclineCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.28, 0.20))),
                border: Border::default().rounded(8.0 * s).color(C_SUCCESS),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.calling {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("📞 Звонок: {}…", name)).size(px(13.0, s)).color(C_TEXT).width(Fill),
                    ghost_button("Отменить", Message::CancelCall, s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(C_CARD)),
                border: Border::default().rounded(8.0 * s).color(C_BORDER),
                ..Default::default()
            })
            .into(),
        )
    } else if let Some(peer) = app.call {
        let name = app.peer_name(peer);
        Some(
            container(
                row![
                    text(format!("🔊 Идём звонок с {}", name)).size(px(13.0, s)).color(C_TEXT).width(Fill),
                    primary_button("Завершить", Some(Message::EndCall), s),
                ]
                .spacing(px(10.0, s))
                .align_y(Alignment::Center)
                .width(Fill),
            )
            .padding(8.0 * s)
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.16, 0.22, 0.32))),
                border: Border::default().rounded(8.0 * s).color(C_PRIMARY),
                ..Default::default()
            })
            .into(),
        )
    } else {
        None
    };

    // Тосты: поверх контента, сверху.
    let toasts: Option<Element<'_, Message>> = if app.toasts.is_empty() {
        None
    } else {
        let items: Vec<Element<'_, Message>> = app
            .toasts
            .iter()
            .map(|(t, _)| {
                text(t.as_str())
                    .size(px(12.0, s))
                    .color(C_TEXT)
                    .into()
            })
            .collect();
        Some(
            container(Column::from_vec(items).spacing(px(4.0, s)))
                .padding(8.0 * s)
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(C_CARD)),
                    border: Border::default().rounded(8.0 * s).color(C_BORDER),
                    ..Default::default()
                })
                .into(),
        )
    };

    let mut top = column![].spacing(px(8.0, s));
    if let Some(b) = banner {
        top = top.push(b);
    }
    if let Some(t) = toasts {
        top = top.push(t);
    }

    container(
        column![top, row![sidebar(app, s), main].width(Fill).height(Fill)]
            .spacing(px(8.0, s))
            .padding(px(8.0, s))
            .width(Fill)
            .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(C_BG)),
        ..Default::default()
    })
    .into()
}

fn run_gui(mesh: Mesh) -> iced::Result {
    iced::application(
        move || {
            let app = App::new(mesh.clone());
            (app, iced::Task::none())
        },
        update,
        view,
    )
    .title("meshcall")
    .subscription(subscription)
    .theme(|_: &App| {
        Theme::custom(
            "meshcall",
            iced::theme::Palette {
                background: C_BG,
                text: C_TEXT,
                primary: C_PRIMARY,
                success: C_SUCCESS,
                warning: C_WARNING,
                danger: C_DANGER,
            },
        )
    })
    .window(iced::window::Settings {
        size: Size::new(960.0, 640.0),
        min_size: Some(Size::new(680.0, 480.0)),
        ..Default::default()
    })
    .centered()
    .run()
}

// ─────────────── main ───────────────

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let args = parse_args();

    // MultiThread runtime: GUI (winit) живёт на main thread, сетевые таски — в runtime.
    // rt.enter() даёт ambient tokio-контекст на main thread — iced может спавнить таски.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .context("tokio runtime")?;
    let _guard = rt.enter();

    let cli_mode = args.cli;
    let mesh = rt.block_on(setup(args))?;

    if cli_mode {
        rt.block_on(run_cli())?;
    } else {
        run_gui(mesh)?; // iced::Error: std::error -> anyhow
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_group_roundtrip() {
        let id = PeerId::random();
        let cert = vec![0xabu8; 32];
        let payload =
            invite_payload(&ChatId::Group("abcd".to_string()), id, Some("1.2.3.4:443"), &hex_encode(&cert))
                .unwrap();
        let inv = parse_invite(&payload).unwrap();
        match inv.kind {
            InviteKind::Group(code) => assert_eq!(code, "abcd"),
            _ => panic!("ожидалась группа"),
        }
        assert_eq!(inv.addr.unwrap().to_string(), "1.2.3.4:443");
        assert_eq!(inv.cert_der.unwrap(), cert);
    }

    #[test]
    fn invite_peer_without_addr() {
        let id = PeerId::random();
        let payload =
            invite_payload(&ChatId::Dm(PeerId::random()), id, None, &hex_encode(&[1, 2, 3]))
                .unwrap();
        let inv = parse_invite(&payload).unwrap();
        match inv.kind {
            InviteKind::Peer(pid) => assert_eq!(pid, id),
            _ => panic!("ожидался пир"),
        }
        assert!(inv.addr.is_none());
        assert_eq!(inv.cert_der.unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn system_has_no_invite() {
        assert!(invite_payload(&ChatId::System, PeerId::random(), None, "ab").is_none());
    }

    #[test]
    fn invite_bad_links_rejected() {
        assert!(parse_invite("https://example.com").is_err());
        assert!(parse_invite("meshcall:peer:zzzz").is_err());
        assert!(parse_invite("meshcall:group:").is_err());
        assert!(parse_invite("meshcall:peer:aa@not:port").is_err());
    }
}