//! Сетевой слой: Mesh-состояние, QUIC-соединения, отправка сообщений, DHT.

use quinn::Connection as QuinnConnection;
use quinn::Endpoint;
use bytes::Bytes;
use mc_net::{dht, DiscoveredPeer};
use mc_protocol::{
    decode, encode, ChatTag, FounderVouch, Message as Wire, PeerId, Profile,
};
use mc_protocol::identity::IdentityKey;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

use crate::audio_ctl::AudioCtl;
use crate::events;

/// Уникальный id каждого сообщения — дедуп при рассылке.
static MSG_ID: AtomicU64 = AtomicU64::new(1);

/// peer -> соединения (может быть несколько: inbound + outbound)
/// addr -> peer (быстрая привязка входящих)
/// TOFU: leaf-сертификат TLS -> peer id (один сертификат = одна личность)
/// уже поздоровались: один PeerJoined на пир, сбрасывается при PeerLeft
/// динамики: sender для декодированных семплов (меняется при смене устройства)
#[derive(Clone)]
pub struct Mesh {
    pub(crate) conns: Arc<Mutex<HashMap<PeerId, Vec<Arc<QuinnConnection>>>>>,
    pub(crate) addr_peer: Arc<Mutex<HashMap<SocketAddr, PeerId>>>,
    pub(crate) cert_peer: Arc<Mutex<HashMap<Vec<u8>, PeerId>>>,
    pub(crate) greeted: Arc<Mutex<HashSet<PeerId>>>,
    pub(crate) out_tx: Arc<Mutex<mpsc::Sender<Vec<f32>>>>,
    pub(crate) mute: Arc<AtomicBool>,
    pub(crate) my_id: PeerId,
    pub(crate) my_name: Arc<Mutex<String>>,
    pub(crate) audio: AudioCtl,
    pub(crate) creator: Option<Arc<IdentityKey>>,
    pub(crate) vouch: Arc<Mutex<Option<FounderVouch>>>,
    pub(crate) seen_msgs: Arc<Mutex<HashMap<PeerId, HashSet<u64>>>>,
    pub(crate) endpoint: Endpoint,
    pub(crate) cert_hex: String,
    pub(crate) profile: Arc<Mutex<Option<Profile>>>,
    pub(crate) call: Arc<Mutex<Option<PeerId>>>,
    pub(crate) incoming: Arc<Mutex<Option<PeerId>>>,
    /// Для DHT на лету (кнопка «Включить DHT» в настройках).
    pub(crate) identity_key: IdentityKey,
    pub(crate) ca_cert_der: Vec<u8>,
    pub(crate) quic_port: u16,
    pub(crate) dht_port: u16,
    /// found_tx живёт в Mesh, чтобы found_rx диалера не умирал.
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
        let bytes = Bytes::from(msg);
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
        let bytes = Bytes::from(msg);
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
        let bytes = Bytes::from(encode(msg));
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
                let _ = conn.send_datagram(Bytes::from(msg.clone()));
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
        let opts = dht::DhtOptions {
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
            match dht::DhtNode::new(opts).await {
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
        let bytes = Bytes::from(self.hello_bytes());
        for list in self.conns.lock().unwrap().values() {
            for conn in list {
                let _ = conn.send_datagram(bytes.clone());
            }
        }
    }
}
