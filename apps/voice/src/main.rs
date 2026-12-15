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

use anyhow::{Context, Result};
use cpal::Stream;
use mc_audio::{OpusDecoder, FRAME_SAMPLES};
use mc_net::{
    broadcast_discover, dial, discovery_listener, gen_identity, listen, DiscoveredPeer,
    IdentityCerts,
};
use mc_protocol::{decode, encode, PeerId};
use mc_protocol::{govban, illicit, links, profanity};
use mc_protocol::Message as Wire; // GUI свой Message — не конфликтует
use quinn::{Connection, Endpoint};

mod recovery;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::BroadcastStream;

const DEFAULT_PORT: u16 = 4433;
const CHAT_HISTORY_MAX: usize = 300;

// ─────────────── события mesh -> UI/CLI ───────────────

#[derive(Clone, Debug)]
enum MeshEvent {
    Chat { from: PeerId, text: String },
    PeerJoined { peer_id: PeerId, name: String },
    PeerLeft { peer_id: PeerId },
    Voice { from: PeerId },
    MicLevel(f32),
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
}

impl Mesh {
    fn send_chat(&self, text: &str) {
        let msg = encode(&Wire::Chat {
            from: self.my_id,
            text: text.to_string(),
        });
        let bytes = bytes::Bytes::from(msg);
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

/// Постоянная идентичность: peer.id + CA (ca.crt/ca.key) + leaf (node.crt/node.key).
/// Старый формат (без ca.*) детектится автоматически и перегенерируется.
fn load_identity() -> Result<(PeerId, IdentityCerts)> {
    let dir = config_dir()?;
    let id_path = dir.join("peer.id");
    let ca_cert_path = dir.join("ca.crt");
    let ca_key_path = dir.join("ca.key");
    let node_cert_path = dir.join("node.crt");
    let node_key_path = dir.join("node.key");

    if id_path.exists()
        && ca_cert_path.exists()
        && ca_key_path.exists()
        && node_cert_path.exists()
        && node_key_path.exists()
    {
        let id_hex = std::fs::read_to_string(&id_path)?.trim().to_string();
        let id = PeerId::from_hex(&id_hex)
            .ok_or_else(|| anyhow::anyhow!("битый peer.id в {}", id_path.display()))?;
        return Ok((
            id,
            IdentityCerts {
                ca_cert_der: std::fs::read(&ca_cert_path)?,
                ca_key_der: std::fs::read(&ca_key_path)?,
                leaf_cert_der: std::fs::read(&node_cert_path)?,
                leaf_key_der: std::fs::read(&node_key_path)?,
            },
        ));
    }

    let certs = gen_identity()?;
    let id = PeerId::random();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&id_path, id.to_hex())?;
    std::fs::write(&ca_cert_path, &certs.ca_cert_der)?;
    std::fs::write(&ca_key_path, &certs.ca_key_der)?;
    std::fs::write(&node_cert_path, &certs.leaf_cert_der)?;
    std::fs::write(&node_key_path, &certs.leaf_key_der)?;
    Ok((id, certs))
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Все файлы идентичности из config dir — для recovery-экспорта.
fn identity_files() -> Result<Vec<(String, Vec<u8>)>> {
    let dir = config_dir()?;
    let mut files = Vec::new();
    for name in ["peer.id", "ca.crt", "ca.key", "node.crt", "node.key"] {
        files.push((name.to_string(), std::fs::read(dir.join(name))?));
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
    let (my_id, certs) = load_identity()?;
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
    let mute = Arc::new(AtomicBool::new(false));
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

    let mesh = Mesh {
        conns: Arc::new(Mutex::new(HashMap::new())),
        addr_peer: Arc::new(Mutex::new(HashMap::new())),
        greeted: Arc::new(Mutex::new(HashSet::new())),
        out_tx,
        mute,
        my_id,
        my_name: Arc::new(Mutex::new(args.name.clone())),
        audio,
    };

    // уровень микрофона -> события UI (throttled в capture до 10 Гц)
    tokio::spawn(async move {
        while let Some(level) = level_rx.recv().await {
            emit(MeshEvent::MicLevel(level));
        }
    });

    // LAN discovery: отвечает на DISCOVER, отдаёт найденных пиров (addr + cert)
    let (found_tx, mut found_rx) = mpsc::channel::<DiscoveredPeer>(32);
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
                        let hello = encode(&Wire::Hello {
                            peer_id: mesh_in.my_id,
                            display_name: mesh_in.my_name.lock().unwrap().clone(),
                        });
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
    if args.dht_enabled {
        let bootstraps = load_bootstraps(&args.bootstraps_cli)?;
        if bootstraps.is_empty() {
            tracing::warn!("--dht: нет bootstrap-узлов — ждём входящие анонсы (--bootstrap host:port)");
        }
        let opts = mc_net::dht::DhtOptions {
            my_id,
            quic_port: args.port,
            ca_cert_der: certs.ca_cert_der.clone(),
            dht_port: args.dht_port,
            bootstrap: bootstraps,
            connect: args.connect,
            found_tx: found_tx.clone(),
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
                                tracing::debug!("voice: {} байт -> пирам", pkt.len());
                                let msg = encode(&Wire::VoiceFrame {
                                    from: mesh_d.my_id,
                                    seq: 0,
                                    payload: pkt,
                                });
                                let bytes = bytes::Bytes::from(msg);
                                for list in mesh_d.conns.lock().unwrap().values() {
                                    for conn in list {
                                        let _ = conn.send_datagram(bytes.clone());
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
    let hello = encode(&Wire::Hello {
        peer_id: mesh.my_id,
        display_name: mesh.my_name.lock().unwrap().clone(),
    });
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
                    }) => {
                        mesh.addr_peer.lock().unwrap().insert(addr, pid);
                        peer_id = Some(pid);
                        register_conn(&mesh, pid, conn.clone());
                        if mesh.greeted.lock().unwrap().insert(pid) {
                            emit(MeshEvent::PeerJoined {
                                peer_id: pid,
                                name: display_name,
                            });
                        }
                    }
                    Ok(Wire::Chat { from, text }) => {
                        emit(MeshEvent::Chat { from, text });
                    }
                    Ok(Wire::VoiceFrame { from, payload, .. }) => {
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

// ─────────────── CLI-режим (--cli) ───────────────

async fn run_cli(mesh: Mesh) -> Result<()> {
    let mut rx = EVENTS.get().unwrap().subscribe();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                match line {
                    Ok(Some(text)) if !text.trim().is_empty() => mesh.send_chat(&text),
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            ev = rx.recv() => match ev {
                Ok(MeshEvent::Chat { from, text }) => println!("[{}] {text}", short_id(from)),
                Ok(MeshEvent::PeerJoined { peer_id, name }) => {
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
    button, column, pick_list, progress_bar, row, scrollable, text, text_input, toggler,
};
use iced::{Alignment, Color, Element, Fill, Padding, Size, Theme};

struct PeerState {
    name: String,
    last_spoke: Option<Instant>,
}

struct ChatLine {
    who: String,
    text: String,
    mine: bool,
}

struct App {
    mesh: Mesh,
    my_name: String,
    name_draft: String,
    my_id: PeerId,
    peers: HashMap<PeerId, PeerState>,
    chat: Vec<ChatLine>,
    input: String,
    muted: bool,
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
        Self {
            my_id: mesh.my_id,
            my_name: my_name.clone(),
            name_draft: my_name,
            mesh,
            peers: HashMap::new(),
            chat: Vec::new(),
            input: String::new(),
            muted: false,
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
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: format!(
                            "сообщение заблокировано фильтром: {} (совпадение: «{}»)",
                            illicit_category_name(hit.category),
                            hit.token
                        ),
                        mine: false,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if let Some(token) = prof_hit {
                    // Мат и оскорбления в собственных сообщениях тоже не уходят
                    // (если не разрешены в настройках).
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: format!(
                            "сообщение заблокировано фильтром: нецензурная лексика (совпадение: «{}»)",
                            token
                        ),
                        mine: false,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else if !app.allow_links && links::contains_link(&text) {
                    // Ссылки без разрешения юзера не уходят в сеть.
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: "сообщение заблокировано: ссылка без разрешения юзера (разрешите отправку ссылок в настройках)".into(),
                        mine: false,
                    });
                    trim_chat(app);
                    app.input.clear();
                } else {
                    app.mesh.send_chat(&text);
                    app.chat.push(ChatLine {
                        who: app.my_name.clone(),
                        text,
                        mine: true,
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
            if app.muted {
                app.mic_level = 0.0;
            }
            iced::Task::none()
        }
        Message::ToggleProfanity => {
            app.allow_profanity = !app.allow_profanity;
            save_device(
                "profanity.txt",
                Some(if app.allow_profanity { "1" } else { "0" }),
            );
            app.chat.push(ChatLine {
                who: "система".into(),
                text: if app.allow_profanity {
                    "нецензурная лексика в чате разрешена".into()
                } else {
                    "нецензурная лексика в чате скрыта".into()
                },
                mine: false,
            });
            trim_chat(app);
            iced::Task::none()
        }
        Message::ToggleLinks => {
            app.allow_links = !app.allow_links;
            save_device("links.txt", Some(if app.allow_links { "1" } else { "0" }));
            app.chat.push(ChatLine {
                who: "система".into(),
                text: if app.allow_links {
                    "отправка ссылок в чате разрешена".into()
                } else {
                    "отправка ссылок в чате заблокирована".into()
                },
                mine: false,
            });
            trim_chat(app);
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
                        app.chat.push(ChatLine {
                            who: "система".into(),
                            text: format!("микрофон не переключился: {e}"),
                            mine: false,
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
                        app.chat.push(ChatLine {
                            who: "система".into(),
                            text: format!("динамики не переключились: {e}"),
                            mine: false,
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
                app.chat.push(ChatLine {
                    who: "система".into(),
                    text: "имя не может быть пустым".into(),
                    mine: false,
                });
                trim_chat(app);
            } else if let Some(reason) = name_blocked(&name) {
                // Своё имя проходит тот же фильтр, что и чужие: с таким именем
                // другие клиенты всё равно отключатся при подключении.
                app.chat.push(ChatLine {
                    who: "система".into(),
                    text: format!("нельзя поставить такое имя: {reason}"),
                    mine: false,
                });
                trim_chat(app);
            } else {
                save_device("name.txt", Some(&name));
                *app.mesh.my_name.lock().unwrap() = name.clone();
                app.my_name = name.clone();
                app.chat.push(ChatLine {
                    who: "система".into(),
                    text: format!("имя сохранено: @{name} (новое имя увидят новые соединения)"),
                    mine: false,
                });
                trim_chat(app);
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
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: "recovery-код готов — сохрани его вместе с козырьком в надёжном месте".into(),
                        mine: false,
                    });
                    trim_chat(app);
                }
                Err(e) => {
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: format!("экспорт не удался: {e}"),
                        mine: false,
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
                        app.chat.push(ChatLine {
                            who: "система".into(),
                            text: "идентичность восстановлена — Перезапусти приложение, чтобы она применилась".into(),
                            mine: false,
                        });
                        trim_chat(app);
                    }
                    Err(e) => {
                        app.chat.push(ChatLine {
                            who: "система".into(),
                            text: format!("запись файлов не удалась: {e}"),
                            mine: false,
                        });
                        trim_chat(app);
                    }
                },
                Err(e) => {
                    app.chat.push(ChatLine {
                        who: "система".into(),
                        text: format!("импорт не удался: {e}"),
                        mine: false,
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
            iced::Task::none()
        }
        Message::MeshEvent(ev) => {
            match ev {
                MeshEvent::Chat { from, text } => {
                    // Входящие сообщения — через тот же контент-фильтр.
                    if let Some(hit) = illicit::check(&text) {
                        match hit.category {
                            // Откровенный контент — прячем сообщение, пир остаётся.
                            illicit::IllicitCategory::Explicit => {
                                app.chat.push(ChatLine {
                                    who: "система".into(),
                                    text: format!(
                                        "сообщение скрыто: откровенный контент (совпадение: «{}»)",
                                        hit.token
                                    ),
                                    mine: false,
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
                                );
                            }
                        }
                        trim_chat(app);
                        return iced::Task::none();
                    }
                    // Мат/оскорбления во входящих — прячем сообщение, пир остаётся
                    // (если не разрешены в настройках).
                    if !app.allow_profanity {
                        if let Some(token) = profanity::check(&text) {
                            app.chat.push(ChatLine {
                                who: "система".into(),
                                text: format!(
                                    "сообщение скрыто: нецензурная лексика (совпадение: «{}»)",
                                    token
                                ),
                                mine: false,
                            });
                            trim_chat(app);
                            return iced::Task::none();
                        }
                    }
                    let who = app
                        .peers
                        .get(&from)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| short_id(from));
                    app.chat.push(ChatLine {
                        who,
                        text,
                        mine: false,
                    });
                    trim_chat(app);
                }
                MeshEvent::PeerJoined { peer_id, name } => {
                    // Программный бан: имперсонация госоргана или запрещённый
                    // контент в имени — разрываем соединение, пира не показываем.
                    if let Some(reason) = name_blocked(&name) {
                        ban_peer(app, peer_id, &name, &reason);
                        return iced::Task::none();
                    }
                    app.peers.insert(peer_id, PeerState { name, last_spoke: None });
                }
                MeshEvent::PeerLeft { peer_id } => {
                    app.peers.remove(&peer_id);
                }
                MeshEvent::Voice { from } => {
                    if let Some(ps) = app.peers.get_mut(&from) {
                        ps.last_spoke = Some(Instant::now());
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
    if app.chat.len() > CHAT_HISTORY_MAX {
        app.chat.drain(..app.chat.len() - CHAT_HISTORY_MAX);
    }
}

/// Программный бан пира: метим забаненным, рвём соединения, пишем в чат.
/// Возвращает true, если бан первый (чтобы не спамить чат при переподключениях).
fn ban_peer(app: &mut App, peer_id: PeerId, name: &str, reason: &str) -> bool {
    let first_time = app.banned.insert(peer_id);
    if first_time {
        app.chat.push(ChatLine {
            who: "система".into(),
            text: format!("заблокирован аккаунт «{name}»: {reason}"),
            mine: false,
        });
        trim_chat(app);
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
    ])
}

fn view(app: &App) -> Element<'_, Message> {
    let gray = Color::from_rgb(0.55, 0.55, 0.6);

    // ── шапка ──
    let header = column![
        text(format!("@{} #{}", app.my_name, short_id(app.my_id))).size(20),
        text("P2P mesh, без серверов").size(12).color(gray),
    ]
    .spacing(2);

    // ── пир-лист ──
    let mut peers: Vec<(&PeerId, &PeerState)> = app.peers.iter().collect();
    peers.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
    let peer_rows: Vec<Element<'_, Message>> = if peers.is_empty() {
        vec![text("Никого нет — ждём пиров…").size(13).color(gray).into()]
    } else {
        peers
            .iter()
            .map(|(_, ps)| {
                let speaking = ps.last_spoke.is_some();
                row![
                    text(if speaking { "●" } else { "○" }).color(if speaking {
                        Color::from_rgb(0.35, 0.85, 0.5)
                    } else {
                        gray
                    }),
                    text(ps.name.clone()).width(Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            })
            .collect()
    };
    let peer_list = column![
        text("Участники").size(13).color(gray),
        column(peer_rows).spacing(6),
    ]
    .spacing(6);

    // ── чат: новые сверху ──
    let chat_lines: Vec<Element<'_, Message>> = app
        .chat
        .iter()
        .rev()
        .map(|line| {
            let who_color = if line.mine {
                Color::from_rgb(0.45, 0.65, 0.95)
            } else {
                Color::from_rgb(0.95, 0.7, 0.4)
            };
            let body_color = if line.mine {
                Color::from_rgb(0.85, 0.87, 0.9)
            } else {
                Color::from_rgb(0.75, 0.77, 0.8)
            };
            row![
                text(format!("{}:", line.who)).size(13).color(who_color),
                text(line.text.clone()).size(13).color(body_color),
            ]
            .spacing(6)
            .into()
        })
        .collect();
    let chat = scrollable(column(chat_lines).spacing(4)).height(320);

    // ── ввод ──
    let input_row = row![
        text_input("Сообщение…", &app.input)
            .on_input(Message::InputChanged)
            .on_submit(Message::Send)
            .width(Fill),
        button("➤").on_press_maybe(
            if app.input.trim().is_empty() {
                None
            } else {
                Some(Message::Send)
            },
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // ── микрофон + выбор устройств ──
    let mic_row = row![
        toggler(!app.muted)
            .label("микрофон")
            .on_toggle(|_| Message::ToggleMic),
        progress_bar(0.0..=1.0, (app.mic_level * 5.0).clamp(0.0, 1.0)).length(160),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mic_pick = row![
        text("микрофон:").size(13).color(gray),
        pick_list(
            app.mic_devices.clone(),
            Some(app.mic_selected.clone()),
            Message::MicDevice,
        )
        .width(Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let spk_pick = row![
        text("динамики:").size(13).color(gray),
        pick_list(
            app.spk_devices.clone(),
            Some(app.spk_selected.clone()),
            Message::SpkDevice,
        )
        .width(Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // ── профиль: ник + полный PeerId с копированием ──
    let name_row = row![
        text("ник:").size(13).color(gray),
        text_input("твой ник…", &app.name_draft)
            .on_input(Message::NameChanged)
            .on_submit(Message::SaveName)
            .width(Fill),
        button("Сохранить")
            .on_press_maybe(if app.name_draft.trim().is_empty() {
                None
            } else {
                Some(Message::SaveName)
            }),
        button("📋 ник").on_press(Message::CopyName),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let peerid = app.my_id.to_hex();
    let peerid_row = row![
        text("ID:").size(13).color(gray),
        text(format!(
            "{}…{}",
            &peerid[..8],
            &peerid[peerid.len() - 8..]
        ))
        .size(12)
        .color(gray)
        .width(Fill),
        button("📋 ID").on_press(Message::CopyPeerId),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let profile = column![
        text("Профиль").size(13).color(gray),
        name_row,
        peerid_row,
    ]
    .spacing(6);

    // ── настройки: опции чата ──
    let prof_row = row![
        button(if app.allow_profanity { "[✓]" } else { "[ ]" })
            .on_press(Message::ToggleProfanity),
        text("нецензурная лексика в чате").size(13),
        text(if app.allow_profanity { "разрешена" } else { "скрыта" })
            .size(12)
            .color(gray),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let links_row = row![
        button(if app.allow_links { "[✓]" } else { "[ ]" })
            .on_press(Message::ToggleLinks),
        text("отправка ссылок в чате").size(13),
        text(if app.allow_links { "разрешена" } else { "заблокирована" })
            .size(12)
            .color(gray),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let settings = column![
        text("Настройки").size(13).color(gray),
        prof_row,
        links_row,
    ]
    .spacing(6);

    // ── recovery: экспорт/импорт идентичности ──
    let pass_input = text_input("козырёк восстановления…", &app.recover_pass)
        .on_input(Message::RecoverPassChanged)
        .secure(true)
        .width(Fill);
    let code_input = text_input("mc1:… (код восстановления)", &app.recover_code)
        .on_input(Message::RecoverCodeChanged)
        .width(Fill);
    let export_btn = button("Экспорт").on_press_maybe(
        if app.recover_pass.trim().is_empty() {
            None
        } else {
            Some(Message::ExportRecovery)
        },
    );
    let import_btn = button("Импорт").on_press_maybe(
        if app.recover_code.trim().is_empty() || app.recover_pass.trim().is_empty() {
            None
        } else {
            Some(Message::ImportRecovery)
        },
    );
    let recover_row = row![
        text("recovery:").size(13).color(gray),
        pass_input,
        export_btn,
        import_btn,
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let recover_code_row = row![code_input];

    column![
        header,
        iced::widget::rule::horizontal(1.0),
        peer_list,
        chat,
        input_row,
        mic_row,
        mic_pick,
        spk_pick,
        profile,
        settings,
        recover_row,
        recover_code_row,
    ]
    .padding(Padding::new(16.0))
    .spacing(14)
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
    .theme(|_: &App| Theme::Dark)
    .window_size(Size::new(560.0, 820.0))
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
        rt.block_on(run_cli(mesh))?;
    } else {
        run_gui(mesh)?; // iced::Error: std::error -> anyhow
    }
    Ok(())
}