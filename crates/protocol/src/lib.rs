//! Протокол meshcall: идентификаторы, сообщения, кодирование.

pub mod govban;
pub mod identity;
pub mod illicit;
pub mod links;
pub mod profanity;

use anyhow::{Result, bail};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Идентификатор пира: 32 случайных байта (фаза 2: ed25519-ключ + подпись).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PeerId(pub [u8; 32]);

impl PeerId {
    pub fn random() -> Self {
        let mut rng = rand::rng();
        let mut bytes = [0u8; 32];
        rng.fill(&mut bytes);
        PeerId(bytes)
    }

    /// Полный hex (64 символа) — для wire-формата (discovery и т.п.).
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(64);
        for b in &self.0 {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    /// Строгий парсер полного hex. Не 64 символа — None (никаких нулей молча).
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 {
            return None;
        }
        let mut bytes = [0u8; 32];
        for i in 0..32 {
            bytes[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(PeerId(bytes))
    }
}

impl fmt::Display for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // короткий человекочитаемый вид: первые 8 байт в hex
        for (i, b) in self.0.iter().enumerate().take(8) {
            if i > 0 {
                write!(f, "-")?;
            }
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PeerId({self})")
    }
}

/// Сообщения, ходящие по QUIC-соединению.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Message {
    /// Приветствие при установлении соединения.
    Hello { peer_id: PeerId, display_name: String },
    /// Текстовое сообщение чата.
    Chat { from: PeerId, text: String },
    /// Аудиокадр, уже закодированный в Opus.
    VoiceFrame { from: PeerId, seq: u32, payload: Vec<u8> },
}

/// Кадр: [u32 длина][bincode T]. Универсальный фрейминг (Message, DhtMsg, ...).
pub fn frame_encode<T: Serialize>(value: &T) -> Vec<u8> {
    let body = bincode::serialize(value).expect("serialize never fails for these types");
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn frame_decode<T: serde::de::DeserializeOwned>(frame: &[u8]) -> Result<T> {
    if frame.len() < 4 {
        bail!("frame too short");
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if frame.len() < 4 + len {
        bail!("frame truncated");
    }
    Ok(bincode::deserialize(&frame[4..4 + len])?)
}

/// Кадр QUIC-сообщения: [u32 длина][bincode Message].
pub fn encode(msg: &Message) -> Vec<u8> {
    frame_encode(msg)
}

pub fn decode(frame: &[u8]) -> Result<Message> {
    frame_decode(frame)
}

// ---------- DHT (фаза 2): Kademlia-lite поверх UDP ----------

/// Namespace meshcall: sha256("meshcall:v1"). Все ключи DHT живут в нём —
/// чужие записи (другой софт на том же порту) отсекаются на уровне ключа.
pub fn mesh_namespace() -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(b"meshcall:v1").into()
}

/// Ключ записи пира в DHT: namespace || peer_id (64 байта).
pub fn node_key(peer_id: &PeerId) -> [u8; 64] {
    let mut key = [0u8; 64];
    key[..32].copy_from_slice(&mesh_namespace());
    key[32..].copy_from_slice(&peer_id.0);
    key
}

/// XOR-расстояние между идентификаторами (Кадмелиа): меньше = ближе.
pub fn xor_distance(a: &PeerId, b: &PeerId) -> [u8; 32] {
    let mut d = [0u8; 32];
    for i in 0..32 {
        d[i] = a.0[i] ^ b.0[i];
    }
    d
}

/// Запись пира в DHT: как до него достучаться и чему доверять.
/// ip — 4 байта (v4) или 16 (v6); получатель перезаписывает своим
/// наблюдаемым source-IP (NAT-reachable адрес).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DhtRecord {
    pub peer_id: PeerId,
    pub ip: Vec<u8>,
    pub quic_port: u16,
    pub ca_cert: Vec<u8>, // DER, якорь доверия для QUIC
    pub expires_unix: u64,
}

impl DhtRecord {
    /// Запись протухла? (TTL продлевается периодическими анонсами.)
    pub fn expired(&self) -> bool {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.expires_unix <= now
    }
}

/// Пир из маршрутной таблицы: id + адрес DHT-узла.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeInfo {
    pub id: PeerId,
    pub ip: Vec<u8>,
    pub dht_port: u16,
}

/// Запросы DHT.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DhtReqKind {
    /// Найти узлы, близкие к пиру, и его запись (если держим).
    /// Namespace не гоняем по wire — он детерминирован (meshcall:v1).
    FindNode { target_id: PeerId, token: u32 },
    /// Объявить свою запись (gossip: получатель хранит + пересылает дальше).
    /// record подписан ed25519-ключом пира (id = sha256(pubkey)).
    Announce { record: crate::identity::SignedAnnounce },
}

/// Ответы DHT.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DhtRespKind {
    /// Ближайшие K узлов к target + записи по ключу (пусто, если не держим).
    Nodes { token: u32, peers: Vec<NodeInfo>, records: Vec<DhtRecord> },
}

/// Конверт DHT поверх UDP: один тип сообщения, запрос или ответ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DhtMsg {
    Query { src: PeerId, req: DhtReqKind },
    Response { src: PeerId, resp: DhtRespKind },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let id = PeerId::random();
        let msg = Message::Chat { from: id, text: "привет, медвед".into() };
        let frame = encode(&msg);
        let back = decode(&frame).unwrap();
        match back {
            Message::Chat { text, .. } => assert_eq!(text, "привет, медвед"),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn peer_id_hex_roundtrip() {
        let id = PeerId::random();
        let hex = id.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(PeerId::from_hex(&hex), Some(id));
        // короткий Display-вид и мусор — не парсятся
        assert_eq!(PeerId::from_hex(&format!("{id}")), None);
        assert_eq!(PeerId::from_hex("zz"), None);
    }

    #[test]
    fn dht_frame_roundtrip() {
        let id = PeerId::random();
        let rec = DhtRecord {
            peer_id: id,
            ip: vec![127, 0, 0, 1],
            quic_port: 4433,
            ca_cert: vec![0xde, 0xad, 0xbe, 0xef],
            expires_unix: 1_900_000_000,
        };
        // запрос: FindNode
        let q = frame_encode(&DhtMsg::Query {
            src: id,
            req: DhtReqKind::FindNode { target_id: id, token: 42 },
        });
        match frame_decode::<DhtMsg>(&q).unwrap() {
            DhtMsg::Query { src, req: DhtReqKind::FindNode { target_id, token } } => {
                assert_eq!(src, id);
                assert_eq!(target_id, id);
                assert_eq!(token, 42);
            }
            other => panic!("не тот вариант: {other:?}"),
        }
        // ответ: Nodes с записями
        let r = frame_encode(&DhtMsg::Response {
            src: id,
            resp: DhtRespKind::Nodes {
                token: 42,
                peers: vec![NodeInfo { id, ip: vec![10, 0, 0, 1], dht_port: 4434 }],
                records: vec![rec.clone()],
            },
        });
        match frame_decode::<DhtMsg>(&r).unwrap() {
            DhtMsg::Response { resp: DhtRespKind::Nodes { token, peers, records }, .. } => {
                assert_eq!(token, 42);
                assert_eq!(peers.len(), 1);
                assert_eq!(records.len(), 1);
                assert_eq!(records[0], rec);
            }
            other => panic!("не тот вариант: {other:?}"),
        }
        // обрезанный кадр — ошибка, не паника
        assert!(frame_decode::<DhtMsg>(&q[..q.len() / 2]).is_err());
    }

    #[test]
    fn signed_announce_frame_roundtrip() {
        use crate::identity::{IdentityKey, SignedAnnounce};
        let key = IdentityKey::generate();
        let rec = DhtRecord {
            peer_id: key.peer_id(),
            ip: vec![127, 0, 0, 1],
            quic_port: 4433,
            ca_cert: vec![0xde, 0xad, 0xbe, 0xef],
            expires_unix: 1_900_000_000,
        };
        let signed = SignedAnnounce::sign(&key, &rec);
        let frame = frame_encode(&DhtMsg::Query {
            src: key.peer_id(),
            req: DhtReqKind::Announce { record: signed },
        });
        match frame_decode::<DhtMsg>(&frame).unwrap() {
            DhtMsg::Query { src, req: DhtReqKind::Announce { record } } => {
                assert_eq!(src, key.peer_id());
                assert_eq!(record.record, rec);
                assert!(record.verify().is_ok());
            }
            other => panic!("не тот вариант: {other:?}"),
        }
    }

    #[test]
    fn namespace_and_keys() {
        // детерминированный namespace + ключ = namespace || peer_id
        let ns = mesh_namespace();
        assert_eq!(ns, mesh_namespace());
        let id = PeerId::random();
        let key = node_key(&id);
        assert_eq!(&key[..32], &ns[..]);
        assert_eq!(&key[32..], &id.0[..]);
        // xor-расстояние: с собой — ноль, симметрично
        let other = PeerId::random();
        assert_eq!(xor_distance(&id, &id), [0u8; 32]);
        assert_eq!(xor_distance(&id, &other), xor_distance(&other, &id));
    }
}