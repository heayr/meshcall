//! Сетевой слой: Mesh, QUIC-соединения, discovery/DHT, приём и отправка.

use crate::*;
use anyhow::{Context, Result};
use mc_audio::{OpusDecoder, FRAME_SAMPLES};
use mc_net::{broadcast_discover, dial, discovery_listener, listen, DiscoveredPeer};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{decode, encode, ChatTag, FounderVouch, Message as Wire, PeerId, Profile};
use quinn::{Connection, Endpoint};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

#[derive(Clone)]
pub(crate) struct Mesh {
    /// peer -> соединения (может быть несколько: inbound + outbound)
    pub(crate) conns: Arc<Mutex<HashMap<PeerId, Vec<Arc<Connection>>>>>,
    /// addr -> peer (быстрая привязка входящих)
    pub(crate) addr_peer: Arc<Mutex<HashMap<SocketAddr, PeerId>>>,
    /// TOFU: leaf-сертификат TLS -> peer id (один сертификат = одна личность).
    pub(crate) cert_peer: Arc<Mutex<HashMap<Vec<u8>, PeerId>>>,
    /// уже поздоровались: один PeerJoined на пир, сбрасывается при PeerLeft
    pub(crate) greeted: Arc<Mutex<HashSet<PeerId>>>,
    /// динамики: sender для декодированных семплов (меняется при смене устройства)
    pub(crate) out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    pub(crate) mute: Arc<AtomicBool>,
    pub(crate) my_id: PeerId,
    /// Имя шарится по Arc<Mutex>: GUI может менять его на лету,
    /// все Hello-сообщения читают актуальное значение.
    pub(crate) my_name: Arc<Mutex<String>>,
    pub(crate) audio: AudioCtl,
    /// Ключ основателя (creator.key): если есть — мы основатель и выдаём vouche.
    pub(crate) creator: Option<Arc<IdentityKey>>,
    /// Выданный нам vouche (если основатель пометил нас) — живёт в vouch.key.
    pub(crate) vouch: Arc<Mutex<Option<FounderVouch>>>,
    /// Дедуп чата: peer -> уже виденные id сообщений.
    pub(crate) seen_msgs: Arc<Mutex<HashMap<PeerId, HashSet<u64>>>>,
    /// QUIC endpoint (клон): ручные dial-ы по ссылке-приглашению.
    pub(crate) endpoint: Endpoint,
    /// Мой CA-сертификат (hex): вшиваем в ссылки-приглашения — пинит пира.
    pub(crate) cert_hex: String,
    /// Публичный профиль (имя/фамилия/телефон): GUI может менять на лету,
    /// все Hello читают актуальное значение.
    pub(crate) profile: Arc<Mutex<Option<Profile>>>,
    /// Активный голосовой звонок (пир): голос сценится на него. None —
    /// общего «комнаты» (голос всем). Ставится при Ring/RingAck.
    pub(crate) call: Arc<Mutex<Option<PeerId>>>,
    /// Входящий звонок: рингтон играет (пока здесь Some), ждём Ответить/Отклонить.
    pub(crate) incoming: Arc<Mutex<Option<PeerId>>>,
    // ── для DHT на лету (кнопка «Включить DHT» в настройках) ──
    pub(crate) identity_key: IdentityKey,
    pub(crate) ca_cert_der: Vec<u8>,
    pub(crate) quic_port: u16,
    pub(crate) dht_port: u16,
    /// Клин found_tx: живёт в.Mesh, чтобы found_rx диалера не умирал.
    pub(crate) dht_found_tx: mpsc::Sender<DiscoveredPeer>,
}

impl Mesh {
    /// Отправить сообщение чата; возвращает wire-id (для удаления/дедупа).
    pub(crate) fn send_chat(&self, chat: &ChatTag, text: &str) -> u64 {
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
    pub(crate) fn send_delete(&self, chat: &ChatTag, id: u64) {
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
    pub(crate) fn send_call_msg(&self, peer: PeerId, msg: &Wire) -> bool {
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
    pub(crate) fn send_ring(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::Ring { from: self.my_id })
    }

    /// Ответить на звонок (RingAck).
    pub(crate) fn send_ring_ack(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::RingAck { from: self.my_id })
    }

    /// Завершить/отклонить звонок (RingEnd).
    pub(crate) fn send_ring_end(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::RingEnd { from: self.my_id })
    }

    /// Выдать vouche конкретному пиру (только если мы основатель).
    pub(crate) fn send_vouch(&self, target: PeerId) -> bool {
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
    pub(crate) fn hello_bytes(&self) -> Vec<u8> {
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
    pub(crate) fn spawn_dht(&self, bootstraps: Vec<SocketAddr>, connect: Vec<PeerId>) {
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
    pub(crate) fn resend_hellos(&self) {
        let bytes = bytes::Bytes::from(self.hello_bytes());
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
    }
}

pub(crate) fn register_conn(mesh: &Mesh, peer_id: PeerId, conn: Arc<Connection>) {
    mesh.conns
        .lock()
        .unwrap()
        .entry(peer_id)
        .or_default()
        .push(conn);
}

/// Убрать соединение из списка пира; если все отвалились — PeerLeft.
pub(crate) fn drop_conn(mesh: &Mesh, peer_id: PeerId, conn: &Arc<Connection>) {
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

// ─────────────── сеть: вся сетевая машина живёт здесь ───────────────

pub(crate) async fn setup(args: Args) -> Result<Mesh> {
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
        cert_peer: Arc::new(Mutex::new(HashMap::new())),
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
                                // Голос только в звонке: без активного звонка кадры дропаем.
                                let call = *mesh_d.call.lock().unwrap();
                                if let Some(peer) = call {
                                    tracing::debug!("voice: {} байт -> звонок {}", pkt_len, short_id(peer));
                                    if let Some(list) = mesh_d.conns.lock().unwrap().get(&peer) {
                                        for conn in list {
                                            let _ = conn.send_datagram(bytes.clone());
                                        }
                                    }
                                }
                                // нет звонка — молча дропаем, никто ничего не слышит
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

pub(crate) async fn try_dial(mesh: &Mesh, endpoint: &Endpoint, peer: &DiscoveredPeer, seen: &mut HashSet<PeerId>) {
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
pub(crate) async fn dial_and_spawn(mesh: &Mesh, endpoint: &Endpoint, peer: &DiscoveredPeer) -> Result<()> {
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
pub(crate) fn spawn_reader(mesh: Mesh, conn: Arc<Connection>) {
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
                        // Одна личность на соединение: второй Hello с другим pid — рвём.
                        if let Some(prev) = peer_id {
                            if prev != pid {
                                tracing::warn!("hello: смена pid на соединении — рву");
                                conn.close(0u32.into(), b"identity change");
                                break;
                            }
                        }
                        // TOFU: pid жёстко привязывается к TLS-сертификату соединения.
                        if let Some(cert) = mc_net::peer_cert_der(&conn) {
                            let mut map = mesh.cert_peer.lock().unwrap();
                            match map.get(&cert) {
                                Some(bound) if *bound != pid => {
                                    drop(map);
                                    tracing::warn!("hello: pid не совпадает с сертификатом — рву");
                                    conn.close(0u32.into(), b"pid mismatch");
                                    break;
                                }
                                _ => {
                                    map.insert(cert, pid);
                                }
                            }
                        }
                        // Удалённое имя/профиль — не доверенные данные: обрезаем.
                        let display_name: String = display_name.chars().take(64).collect();
                        let profile = profile.map(|mut p| {
                            p.first = p.first.chars().take(64).collect();
                            p.last = p.last.chars().take(64).collect();
                            p.phone = p.phone.chars().take(32).collect();
                            p
                        });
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
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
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
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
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
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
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
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        // Состояние call ставит UI и только если это ответ на НАШ звонок.
                        emit(MeshEvent::RingAck { from });
                    }
                    Ok(Wire::RingEnd { from }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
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
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        // Играем только голос собеседника в активном звонке.
                        let call = *mesh.call.lock().unwrap();
                        if call != Some(from) {
                            continue; // нет звонка или чужой голос — молча дропаем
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
