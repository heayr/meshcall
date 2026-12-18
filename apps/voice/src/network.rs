//! Сетевой слой: Mesh, QUIC-соединения, discovery/DHT, приём и отправка.

use crate::*;
use anyhow::{Context, Result};
use mc_audio::{OpusDecoder, FRAME_SAMPLES};
use mc_net::{broadcast_discover, dial, discovery_listener, listen, DiscoveredPeer};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{decode, encode, ChatTag, FounderVouch, Message as Wire, PeerId, Profile};
use mc_relay::RelayCtl;
use quinn::{Connection, Endpoint};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// Дефолтный ретранслятор (VPS): wss через Traefik :443. Выключается --no-relay.
pub(crate) const DEFAULT_RELAY_URL: &str = "wss://ms.nologs.website/relay";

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
    /// Выданный нам vouche (root-ключом VPS) — живёт в vouch.key.
    /// Основатель = наш сохранённый vouche валиден; выдать галочку ourselves
    /// нельзя: подписывает только VPS (MC_FOUNDER_ROOT_KEY).
    pub(crate) vouch: Arc<Mutex<Option<FounderVouch>>>,
    /// Дедуп чата: peer -> уже виденные id сообщений.
    pub(crate) seen_msgs: Arc<Mutex<HashMap<PeerId, HashSet<u64>>>>,
    /// Дедуп голоса: peer -> seq последнего принятого кадра (двойная доставка
    /// QUIC+relay: повторный seq дропаем). 0 = не инициализирован.
    pub(crate) voice_seq: Arc<Mutex<HashMap<PeerId, u32>>>,
    /// Relay: sender WSS-конвертов (None — relay выключен).
    pub(crate) relay_tx: Option<mpsc::Sender<RelayCtl>>,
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
    /// Локальная камера включена в звонке (VideoState).
    pub(crate) video_on: Arc<AtomicBool>,
    /// Счётчик исходящих видеокадров.
    pub(crate) video_seq: Arc<AtomicU32>,
    /// Сборка входящих видеокадров из чанков (один собеседник в звонке).
    pub(crate) video_rx: Arc<Mutex<VideoRx>>,
    // ── для DHT на лету (кнопка «Включить DHT» в настройках) ──
    pub(crate) identity_key: IdentityKey,
    pub(crate) ca_cert_der: Vec<u8>,
    pub(crate) quic_port: u16,
    pub(crate) dht_port: u16,
    /// Клин found_tx: живёт в.Mesh, чтобы found_rx диалера не умирал.
    pub(crate) dht_found_tx: mpsc::Sender<DiscoveredPeer>,
}

/// Сборка видеокадра из чанков `Wire::VideoFrame`.
#[derive(Default)]
pub(crate) struct VideoRx {
    seq: u32,
    total: u16,
    parts: Vec<Option<Vec<u8>>>,
    got: u16,
}

impl VideoRx {
    pub(crate) fn push(&mut self, from: PeerId, seq: u32, idx: u16, total: u16, payload: Vec<u8>) {
        if total == 0 || idx >= total || total > 4096 || payload.len() > 4096 {
            return;
        }
        if self.seq != seq || self.total != total {
            self.seq = seq;
            self.total = total;
            self.parts = vec![None; total as usize];
            self.got = 0;
        }
        if self.parts[idx as usize].is_none() {
            self.parts[idx as usize] = Some(payload);
            self.got += 1;
        }
        if self.got == self.total {
            let bytes: Vec<u8> = self.parts.drain(..).flatten().flatten().collect();
            self.total = 0;
            self.got = 0;
            // Лимит согласован со store_frame (video.rs): кадр 1280x720 — до 1.5 МБ.
            if bytes.len() > 2 && bytes.len() < 1_500_000 {
                emit(MeshEvent::VideoFrame { from, seq, bytes });
            }
        }
    }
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
        self.relay_chat_leg(&chat, &text, id);
        id
    }

    /// Удалить своё сообщение: всем пирам + relay-ветка.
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
        if let ChatTag::Personal(p) = chat {
            if let Some(tx) = &self.relay_tx {
                let frame = encode(&Wire::Delete {
                    from: self.my_id,
                    chat: chat.clone(),
                    id,
                });
                let _ = tx.try_send(RelayCtl::Data { to: Some(*p), frame });
            }
        }
    }

    /// Ack личного сообщения: «твой Chat <id> дошёл до меня» — у отправителя
    /// загорается одна галочка. Ветка: QUIC-соединение с пиром, иначе relay.
    pub(crate) fn send_ack(&self, peer: PeerId, id: u64) {
        let msg = encode(&Wire::Ack {
            from: self.my_id,
            id,
        });
        if let Some(list) = self.conns.lock().unwrap().get(&peer) {
            let bytes = bytes::Bytes::from(msg.clone());
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
            return;
        }
        if let Some(tx) = &self.relay_tx {
            let _ = tx.try_send(RelayCtl::Data {
                to: Some(peer),
                frame: msg,
            });
        }
    }

    /// Watermark прочтения: «всё до <id> в чате <chat> просмотрено» — у
    /// отправителя загорается вторая галочка. Ветка та же, что у ack.
    pub(crate) fn send_read(&self, peer: PeerId, chat: &ChatTag, id: u64) {
        let msg = encode(&Wire::Read {
            from: self.my_id,
            chat: chat.clone(),
            id,
        });
        if let Some(list) = self.conns.lock().unwrap().get(&peer) {
            let bytes = bytes::Bytes::from(msg.clone());
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
            return;
        }
        if let Some(tx) = &self.relay_tx {
            let _ = tx.try_send(RelayCtl::Data {
                to: Some(peer),
                frame: msg,
            });
        }
    }

    /// Отправить сообщение одному пиру (звонок: Ring/RingAck/RingEnd).
    /// Звонки строго через relay (решение 18.12): LAN-прямой путь выключен —
    /// QUIC-датagram на «мёртвой» сессии (Doze/NAT) исчезает молча, а LAN-звонок
    /// прячет интернет-путь. QUIC — только фолбэк, когда relay выключен
    /// (--no-relay). Дедуп на приёме сохранён (на случай stray-дублей).
    /// false — пир оффлайн (нет relay и нет живого QUIC-коннекта).
    pub(crate) fn send_call_msg(&self, peer: PeerId, msg: &Wire) -> bool {
        // Relay включён — звонок строго через relay, без QUIC-ветки.
        if self.relay_tx.is_some() {
            return self.relay_call_msg(peer, msg);
        }
        // Relay выключен (--no-relay) — единственный путь QUIC (best-effort).
        let mut quic_ok = false;
        {
            let conns = self.conns.lock().unwrap();
            if let Some(list) = conns.get(&peer) {
                let bytes = bytes::Bytes::from(encode(msg));
                for conn in list {
                    match conn.send_datagram(bytes.clone()) {
                        Ok(()) => quic_ok = true,
                        Err(e) => tracing::warn!("звонок: quic->{}: {e}", short_id(peer)),
                    }
                }
            }
        }
        quic_ok
    }

    /// Звонковый Wire через relay; false если relay выключен.
    pub(crate) fn relay_call_msg(&self, peer: PeerId, msg: &Wire) -> bool {
        let tx = match &self.relay_tx {
            Some(t) => t,
            None => return false,
        };
        let frame = encode(msg);
        if tx
            .try_send(RelayCtl::Data {
                to: Some(peer),
                frame,
            })
            .is_err()
        {
            tracing::warn!("relay: звонок не встал в очередь");
            return false;
        }
        true
    }

    /// Leg чата через relay: личка — только если нет прямого QUIC-соединения
    /// с получателем; группа — бродкаст Data{to: None}. Дубликаты с QUIC-веткой
    /// гасит seen_msgs у получателя.
    pub(crate) fn relay_chat_leg(&self, chat: &ChatTag, text: &str, id: u64) {
        let to = match chat {
            ChatTag::Personal(p) => {
                if *p == self.my_id {
                    return;
                }
                if self.conns.lock().unwrap().contains_key(p) {
                    return; // есть прямой QUIC — relay не нужен
                }
                Some(*p)
            }
            ChatTag::Group(_) => None, // бродкаст всем зарегистрированным
        };
        let tx = match &self.relay_tx {
            Some(t) => t,
            None => return,
        };
        let frame = encode(&Wire::Chat {
            from: self.my_id,
            chat: chat.clone(),
            text: text.to_string(),
            id,
        });
        if tx.try_send(RelayCtl::Data { to, frame }).is_err() {
            tracing::warn!("relay: chat-leg не встал в очередь");
        }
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

    /// Позвонить с видео (VideoRing).
    pub(crate) fn send_video_ring(&self, peer: PeerId) -> bool {
        self.send_call_msg(peer, &Wire::VideoRing { from: self.my_id })
    }

    /// Сообщить собеседнику состояние своего видео (вкл/выкл).
    pub(crate) fn send_video_state(&self, peer: PeerId, on: bool) -> bool {
        self.send_call_msg(
            peer,
            &Wire::VideoState {
                from: self.my_id,
                on,
            },
        )
    }

    /// Отправить JPEG-кадр текущему собеседнику в звонке: чанки по
    /// VIDEO_CHUNK байт через QUIC datagram или relay.
    pub(crate) fn send_video_frame(&self, jpeg: &[u8]) -> bool {
        let Some(peer) = *self.call.lock().unwrap() else {
            return false;
        };
        if jpeg.is_empty() {
            return false;
        }
        let chunks: Vec<&[u8]> = jpeg.chunks(crate::video::VIDEO_CHUNK).collect();
        if chunks.len() > u16::MAX as usize {
            return false;
        }
        let total = chunks.len() as u16;
        let seq = self.video_seq.fetch_add(1, Ordering::Relaxed);
        let conns = self.conns.lock().unwrap();
        for (i, chunk) in chunks.iter().enumerate() {
            let frame = encode(&Wire::VideoFrame {
                from: self.my_id,
                seq,
                idx: i as u16,
                total,
                payload: chunk.to_vec(),
            });
            if let Some(list) = conns.get(&peer) {
                let bytes = bytes::Bytes::from(frame);
                for conn in list {
                    let _ = conn.send_datagram(bytes.clone());
                }
            } else if let Some(tx) = &self.relay_tx {
                if tx
                    .try_send(RelayCtl::Data {
                        to: Some(peer),
                        frame,
                    })
                    .is_err()
                {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    }

    /// Мы основатель: наш сохранённый vouche подписан root-ключом VPS.
    pub(crate) fn is_me_founder(&self) -> bool {
        self.vouch
            .lock()
            .unwrap()
            .as_ref()
            .map(|v| v.verify())
            .unwrap_or(false)
    }

    /// Hello: свой vouche (если VPS нас пометил).
    pub(crate) fn hello_bytes(&self) -> Vec<u8> {
        let founder = self.vouch.lock().unwrap().clone();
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

    /// Разослать свежий Hello всем текущим соединениям (после получения vouche).
    pub(crate) fn resend_hellos(&self) {
        let hello = self.hello_bytes();
        let bytes = bytes::Bytes::from(hello.clone());
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
        // relay-бродкаст: hello видят и relay-only пиры
        if let Some(tx) = &self.relay_tx {
            let _ = tx.try_send(RelayCtl::Data { to: None, frame: hello });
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
            drop(conns);
            mark_offline(mesh, peer_id);
        }
    }
}

/// Убрать ВСЕ соединения пира из conns без mark_offline/PeerLeft — пир
/// остаётся в списке, звонок продолжается через relay. Нужно при RingAck,
/// пришедшем через relay-ретрай: QUIC-коннекты к пиру могут быть «мёртвыми»
/// (Doze/NAT) — медиа иначе уходят в пустоту вместо relay-ветки.
impl Mesh {
    pub(crate) fn drop_all_conns(&self, peer_id: PeerId) {
        self.conns.lock().unwrap().remove(&peer_id);
    }
}

/// Пир оффлайн (все соединения упали или relay сказал Offline): чистим
/// greeted, рвём звонок/входящий, эмитим PeerLeft.
pub(crate) fn mark_offline(mesh: &Mesh, peer_id: PeerId) {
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

// ─────────────── dispatch: общий для QUIC-ридера и relay-сессии ───────────────

/// Chat: дедуп по (from, id) — QUIC и relay могут доставить дубликаты.
pub(crate) fn handle_chat(mesh: &Mesh, from: PeerId, chat: ChatTag, text: String, id: u64) {
    let mut seen = mesh.seen_msgs.lock().unwrap();
    if seen.entry(from).or_default().insert(id) {
        if seen.len() > 5000 {
            seen.clear();
        }
        emit(MeshEvent::Chat { from, chat, text, id });
    }
}

pub(crate) fn handle_delete(mesh: &Mesh, from: PeerId, chat: ChatTag, id: u64) {
    // mesh нужен для future-логики (offline-check); пока только emit.
    let _ = mesh;
    emit(MeshEvent::Deleted { from, chat, id });
}

/// Ack:our сообщение доставлено получателем (галочка у отправителя).
pub(crate) fn handle_ack(mesh: &Mesh, _from: PeerId, id: u64) {
    let _ = mesh;
    emit(MeshEvent::Acked { id });
}

/// Read-watermark: пир прочитал до id в чате (вторая галочка у отправителя).
pub(crate) fn handle_read(mesh: &Mesh, from: PeerId, chat: ChatTag, id: u64) {
    let _ = mesh;
    emit(MeshEvent::ReadReceipt { from, chat, id });
}

/// Vouch от основателя: проверяем подпись, сохраняем, рассылаем свежие hello.
pub(crate) fn handle_vouch(mesh: &Mesh, v: FounderVouch) {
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

/// Входящий Ring: если занято другим — сразу RingEnd (send_ring_end сам
/// выбирает QUIC-или-relay). Дубликат того же Rинга (двойная доставка
/// QUIC+relay) — молча игнор, иначе relay-копия убила бы живой входящий.
pub(crate) fn handle_ring(mesh: &Mesh, from: PeerId) {
    let mut inc = mesh.incoming.lock().unwrap();
    if inc.is_none() {
        *inc = Some(from);
        drop(inc);
        emit(MeshEvent::Ring { from });
    } else if *inc == Some(from) {
        drop(inc); // дубликат — игнор
    } else {
        let busy_with = inc.unwrap();
        drop(inc);
        let _ = mesh.send_ring_end(busy_with);
    }
}

pub(crate) fn handle_ring_ack(mesh: &Mesh, from: PeerId, via_relay: bool) {
    // Состояние call ставит UI и только если это ответ на НАШ звонок.
    let _ = mesh;
    emit(MeshEvent::RingAck { from, via_relay });
}

/// Входящий видеозвонок: занято другим — RingEnd, иначе как Ring, но
/// RingVideo. Дубликат того же VideoRing — молча игнор.
pub(crate) fn handle_video_ring(mesh: &Mesh, from: PeerId) {
    let mut inc = mesh.incoming.lock().unwrap();
    if inc.is_none() {
        *inc = Some(from);
        drop(inc);
        emit(MeshEvent::RingVideo { from });
    } else if *inc == Some(from) {
        drop(inc); // дубликат — игнор
    } else {
        let busy_with = inc.unwrap();
        drop(inc);
        let _ = mesh.send_ring_end(busy_with);
    }
}

pub(crate) fn handle_video_state(mesh: &Mesh, from: PeerId, on: bool) {
    // Фильтрацию по активному звонку делает UI.
    let _ = mesh;
    emit(MeshEvent::VideoState { from, on });
}

/// Входящий чанк видеокадра: собираем и эмитим целый JPEG.
pub(crate) fn handle_video_frame(
    mesh: &Mesh,
    from: PeerId,
    seq: u32,
    idx: u16,
    total: u16,
    payload: Vec<u8>,
) {
    if *mesh.call.lock().unwrap() != Some(from) {
        return;
    }
    mesh.video_rx
        .lock()
        .unwrap()
        .push(from, seq, idx, total, payload);
}

/// Звонок закончен/отклонён — чистим состояние.
pub(crate) fn handle_ring_end(mesh: &Mesh, from: PeerId) {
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

/// Голос: играем только собеседника в активном звонке.
/// seq — дедуп двойной доставки (QUIC + relay): повторный seq дропаем.
pub(crate) async fn handle_voice(
    mesh: &Mesh,
    from: PeerId,
    seq: u32,
    payload: &[u8],
    decoder: &mut OpusDecoder,
    buf: &mut [f32],
) {
    let call = *mesh.call.lock().unwrap();
    if call != Some(from) {
        return; // нет звонка или чужой голос — молча дропаем
    }
    // Дедуп: тот же кадр уже принят (дубль QUIC+relay) — молча дропаем.
    {
        let mut last = mesh.voice_seq.lock().unwrap();
        if last.get(&from).is_some_and(|&s| s == seq) {
            return;
        }
        last.insert(from, seq);
    }
    tracing::debug!("voice: принял {} байт от {}", payload.len(), short_id(from));
    if let Ok(n) = decoder.decode(payload, buf) {
        // sender клонируем до await — MutexGuard не Send
        let tx = mesh.out_tx.lock().unwrap().clone();
        let _ = tx.send(buf[..n].to_vec()).await;
    }
    emit(MeshEvent::Voice { from });
}

// ─────────────── сеть: вся сетевая машина живёт здесь ───────────────

pub(crate) async fn setup(args: Args) -> Result<Mesh> {
    let (my_id, certs, identity_key) = load_identity()?;
    // в discovery передаётся CA-сертификат (якорь доверия), не leaf
    let cert_hex = hex_encode(&certs.ca_cert_der);
    tracing::info!("я: {} [{my_id}], QUIC-порт {}, discovery-порт {} (build: heartbeat)", args.name, args.port, args.discovery_port);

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
    let capture = match mc_audio::spawn_capture_with_device(
        pkt_tx.clone(),
        mute.clone(),
        Some(level_tx.clone()),
        mic_eff.clone(),
    ) {
        Ok(s) => Some(s),
        // Android: RECORD_AUDIO мог ещё не быть выдан — диалог показывается
        // асинхронно (lib.rs::ensure_mic_permission), а захват поднимется
        // после выдачи через Message::MicPermissionResult → restart_capture().
        // Старт приложения не должен блокироваться/падать без микрофона
        // (микрофон по дефолту и так выключен — пользователь включает сам).
        Err(e) if cfg!(target_os = "android") => {
            tracing::warn!("микрофон недоступен ({e}) — перезапуск после выдачи пермишена");
            None
        }
        Err(e) => return Err(e.context("микрофон (захват)")),
    };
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

    // Seed MSG_ID от текущего времени (мс): два устройства и рестарт процесса
    // не должны генерить одинаковые id — иначе дедуп handle_chat молча
    // отбрасывает живые сообщения как «дубликаты» (баг синхронизации).
    MSG_ID.store(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(1),
        Ordering::Relaxed,
    );

    let mut mesh = Mesh {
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
        vouch: Arc::new(Mutex::new(load_vouch())),
        seen_msgs: Arc::new(Mutex::new(HashMap::new())),
        voice_seq: Arc::new(Mutex::new(HashMap::new())),
        relay_tx: None,
        profile: Arc::new(Mutex::new(load_profile())),
        call: Arc::new(Mutex::new(None)),
        incoming: Arc::new(Mutex::new(None)),
        video_on: Arc::new(AtomicBool::new(false)),
        video_seq: Arc::new(AtomicU32::new(0)),
        video_rx: Arc::new(Mutex::new(VideoRx::default())),
        identity_key,
        ca_cert_der: certs.ca_cert_der.clone(),
        quic_port: args.port,
        dht_port: args.dht_port,
        dht_found_tx: found_tx.clone(),
    };

    // relay (WSS через Traefik :443): гарантированный путь, когда нет
    // прямого QUIC-соединения. URL: --relay или сохранённый relay.txt;
    // relay.txt отсутствует (первая загрузка) → дефолтный VPS-ретранслятор,
    // пустое содержимое → выключен явно (--no-relay). read_saved_device
    // не годится: он стирает пустую строку в None.
    let relay_url: Option<String> = match args.relay.clone() {
        Some(u) => Some(u),
        None => match config_dir() {
            Ok(dir) => match std::fs::read_to_string(dir.join("relay.txt")) {
                Ok(s) => {
                    let t = s.trim().to_string();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t)
                    }
                }
                Err(_) => Some(DEFAULT_RELAY_URL.to_string()),
            },
            Err(_) => Some(DEFAULT_RELAY_URL.to_string()),
        },
    };
    if let Some(url) = relay_url {
        let (tx, rx) = mpsc::channel::<RelayCtl>(128);
        mesh.relay_tx = Some(tx); // ДО clone — иначе сессия живёт без sender
        crate::relay::spawn(mesh.clone(), &url, rx);
        tracing::info!("relay: {url}");
    }

    // уровень микрофона -> события UI (throttled в capture до 10 Гц)
    tokio::spawn(async move {
        while let Some(level) = level_rx.recv().await {
            emit(MeshEvent::MicLevel(level));
        }
    });

    // heartbeat: доказывает, что runtime жив и поллит таски. На телефоне был
    // случай: сокеты открыты (uid в /proc/net/udp), но пакеты дропаются —
    // таски не читают, runtime замирает. heartbeat в logcat = runtime жив.
    tokio::spawn(async {
        let mut n = 0u32;
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            n += 1;
            tracing::info!("net: heartbeat #{n}");
        }
    });

    // Видеозвонки: цикл локальной камеры (ffmpeg на десктопе, Java-мост на Android).
    crate::video::spawn_video_loop(mesh.clone());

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
            tracing::info!("net: QUIC acceptor запущен");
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
            let mut voice_seq: u32 = 0; // дедуп двойной доставки голоса (QUIC+relay)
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
                                tracing::info!("dialer: rebroadcast — найдено {} пиров", peers.len());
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
                                // Голос только в звонке: без активного звонка кадры дропаем.
                                let call = *mesh_d.call.lock().unwrap();
                                if let Some(peer) = call {
                                    tracing::debug!("voice: {} байт -> звонок {}", pkt_len, short_id(peer));
                                    // seq монотонный: дедуп двойной доставки на приёме.
                                    voice_seq = voice_seq.wrapping_add(1);
                                    let msg = encode(&Wire::VoiceFrame {
                                        from: mesh_d.my_id,
                                        seq: voice_seq,
                                        payload: pkt,
                                    });
                                    if let Some(list) = mesh_d.conns.lock().unwrap().get(&peer) {
                                        let bytes = bytes::Bytes::from(msg.clone());
                                        for conn in list {
                                            let _ = conn.send_datagram(bytes.clone());
                                        }
                                    } else if let Some(tx) = &mesh_d.relay_tx {
                                        // Нет прямого соединения — голос через relay.
                                        let _ = tx.try_send(RelayCtl::Data { to: Some(peer), frame: msg });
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
                        // ✅: vouche валиден (подписан root-ключом VPS) и
                        // привязан именно к этому peer_id. Проверяем на каждом
                        // hello — старый самоподписанный vouche отклоняется.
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
                        handle_chat(&mesh, from, chat, text, id);
                    }
                    Ok(Wire::Delete { from, chat, id }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_delete(&mesh, from, chat, id);
                    }
                    Ok(Wire::Ack { from, id }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_ack(&mesh, from, id);
                    }
                    Ok(Wire::Read { from, chat, id }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_read(&mesh, from, chat, id);
                    }
                    Ok(Wire::Vouch { v }) => handle_vouch(&mesh, v),
                    Ok(Wire::Ring { from }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_ring(&mesh, from);
                    }
                    Ok(Wire::RingAck { from }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_ring_ack(&mesh, from, false);
                    }
                    Ok(Wire::RingEnd { from }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_ring_end(&mesh, from);
                    }
                    Ok(Wire::VideoRing { from }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_video_ring(&mesh, from);
                    }
                    Ok(Wire::VideoState { from, on }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_video_state(&mesh, from, on);
                    }
                    Ok(Wire::VideoFrame { from, seq, idx, total, payload }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_video_frame(&mesh, from, seq, idx, total, payload);
                    }
                    Ok(Wire::VoiceFrame { from, seq, payload }) => {
                        if Some(from) != peer_id {
                            continue; // чужой from — дроп
                        }
                        handle_voice(&mesh, from, seq, &payload, &mut decoder, &mut buf).await;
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
