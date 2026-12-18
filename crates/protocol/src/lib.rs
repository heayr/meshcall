//! Протокол meshcall: идентификаторы, сообщения, кодирование.

pub mod govban;
pub mod identity;
pub mod illicit;
pub mod links;
pub mod profanity;

use anyhow::{Result, bail};
use bincode::Options;
use crate::identity::IdentityKey;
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

/// Публичный профиль пира (имя/фамилия/телефон) — ходит в Hello.
/// Email в wire не входит (bincode: добавление поля ломает совместимость
/// старых клиентов); хранится только локально (email.txt).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub first: String,
    pub last: String,
    pub phone: String,
}

/// Уровень верификации аккаунта.
/// 0 — не верифицирован (не может пользоваться приложением).
/// 1 — пользователь (может писать, звонить).
/// 2 — модератор (может верифицировать других до уровня 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum VerificationLevel {
    None = 0,
    User = 1,
    Moderator = 2,
}

impl VerificationLevel {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => VerificationLevel::User,
            2 => VerificationLevel::Moderator,
            _ => VerificationLevel::None,
        }
    }
}

impl Default for VerificationLevel {
    fn default() -> Self {
        VerificationLevel::None
    }
}

impl fmt::Display for VerificationLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VerificationLevel::None => write!(f, "не верифицирован"),
            VerificationLevel::User => write!(f, "уровень 1 (пользователь)"),
            VerificationLevel::Moderator => write!(f, "уровень 2 (модератор)"),
        }
    }
}

/// Сообщения, ходящие по QUIC-соединению.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Message {
    /// Приветствие при установлении соединения.
    Hello {
        peer_id: PeerId,
        display_name: String,
        founder: Option<FounderVouch>,
        profile: Option<Profile>,
    },
    /// Текстовое сообщение чата.
    Chat {
        from: PeerId,
        chat: ChatTag,
        text: String,
        id: u64,
    },
    /// Удаление своего сообщения (первая минута после отправки).
    Delete { from: PeerId, chat: ChatTag, id: u64 },
    /// Подтверждение доставки: «твой Chat <id> дошёл до меня».
    /// Отправитель рисует одну галочку.
    Ack { from: PeerId, id: u64 },
    /// Прочтение: «всё до <id> в <chat> просмотрено» (watermark).
    /// Отправитель рисует вторую галочку.
    Read { from: PeerId, chat: ChatTag, id: u64 },
    /// Основатель выдаёт vouche конкретному пиру (прямо в соединение).
    Vouch { v: FounderVouch },
    /// Аудиокадр, уже закодированный в Opus.
    VoiceFrame { from: PeerId, seq: u32, payload: Vec<u8> },
    /// Входящий звонок: пир зовёт нас в голосовой звонок (личка).
    Ring { from: PeerId },
    /// Ответ на звонок — обе стороны переходят в режим звонка.
    RingAck { from: PeerId },
    /// Звонок закончен или отклонён (так же — при обрыве соединения).
    RingEnd { from: PeerId },
    /// Видеозвонок: пир зовёт нас в видеозвонок (личка).
    VideoRing { from: PeerId },
    /// Видеокадр (JPEG), разбитый на чанки: seq — номер кадра, idx/total — чанк.
    VideoFrame { from: PeerId, seq: u32, idx: u16, total: u16, payload: Vec<u8> },
    /// Состояние видео собеседника в звонке (вкл/выкл).
    VideoState { from: PeerId, on: bool },
}

/// Куда адресовано сообщение: личка или группа.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatTag {
    Personal(PeerId),
    Group(String),
}

/// ROOT-публичный ключ основателя (запечён в клиент): только vouche,
/// подписанный ЭТИМ ключом, считается валидным. Приватный ключ живёт
/// только на VPS (MC_FOUNDER_ROOT_KEY) и в репозиторий не коммитится.
/// Self-appoint больше не работает: старый creator.key отклоняется здесь.
pub const FOUNDER_ROOT_PUB: [u8; 32] = {
    let hex: &[u8] = b"87bb46cfa1d79605abee9ac32d6dd548294d58a816e73d80ceab23e5f5a76276";
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (hex_nibble(hex[2 * i]) << 4) | hex_nibble(hex[2 * i + 1]);
        i += 1;
    }
    out
};

const fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        _ => panic!("invalid hex in FOUNDER_ROOT_PUB"),
    }
}

/// Поручительство основателя: root-ключ VPS подписывает target||ts||level.
/// level — уровень верификации, который присваивается цели (1 или 2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FounderVouch {
    pub creator_pub: [u8; 32],
    pub target: PeerId,
    pub ts: u64,
    pub level: u8, // 1 = пользователь, 2 = модератор
    pub sig: Vec<u8>,
}

impl FounderVouch {
    pub fn sign(creator: &IdentityKey, target: PeerId, level: u8) -> Self {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut payload = Vec::with_capacity(41);
        payload.extend_from_slice(&target.0);
        payload.extend_from_slice(&ts.to_be_bytes());
        payload.push(level);
        let sig = creator.sign(&payload);
        FounderVouch {
            creator_pub: creator.public(),
            target,
            ts,
            level,
            sig: sig.to_bytes().to_vec(),
        }
    }

    /// Проверка: vouche валиден ТОЛЬКО если подписан root-ключом VPS.
    /// payload = target||ts||level (big-endian). Это единственная точка доверия —
    /// самоподписанные creator.key-vouche отклоняются на первом условии.
    pub fn verify(&self) -> bool {
        if self.creator_pub != FOUNDER_ROOT_PUB {
            return false;
        }
        if self.level > 2 {
            return false;
        }
        let arr: [u8; 64] = match self.sig.as_slice().try_into() {
            Ok(a) => a,
            Err(_) => return false,
        };
        let sig = ed25519_dalek::Signature::from_bytes(&arr);
        let mut payload = Vec::with_capacity(41);
        payload.extend_from_slice(&self.target.0);
        payload.extend_from_slice(&self.ts.to_be_bytes());
        payload.push(self.level);
        IdentityKey::verify(&self.creator_pub, &payload, &sig).is_ok()
    }
}

/// Кадр: [u32 длина][bincode T]. Универсальный фрейминг (Message, DhtMsg, ...).
pub fn frame_encode<T: Serialize>(value: &T) -> Vec<u8> {
    let body = bincode::serialize(value).expect("serialize never fails for these types");
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Максимальный размер кадра: датаграммы и так ~64 КиБ, больше не нужно.
pub const MAX_FRAME_LEN: usize = 64 * 1024;

pub fn frame_decode<T: serde::de::DeserializeOwned>(frame: &[u8]) -> Result<T> {
    if frame.len() < 4 {
        bail!("frame too short");
    }
    let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if len > MAX_FRAME_LEN {
        bail!("frame too big: {len}");
    }
    if frame.len() != 4 + len {
        bail!("frame size mismatch");
    }
    // with_limit: даже заявленная внутри длина не сможет увести аллокации.
    let opts = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(len as u64);
    Ok(opts.deserialize(&frame[4..])?)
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
        let other = PeerId::random();
        let msg = Message::Hello {
            peer_id: id,
            display_name: "Кока-Кола".into(),
            founder: None,
            profile: Some(Profile {
                first: "Иван".into(),
                last: "Петров".into(),
                phone: "+79001234567".into(),
            }),
        };
        let back = decode(&encode(&msg)).unwrap();
        match back {
            Message::Hello {
                peer_id,
                founder,
                profile,
                ..
            } => {
                assert_eq!(peer_id, id);
                assert!(founder.is_none());
                let p = profile.unwrap();
                assert_eq!(p.first, "Иван");
                assert_eq!(p.last, "Петров");
                assert_eq!(p.phone, "+79001234567");
            }
            _ => panic!("wrong variant"),
        }
        let chat = Message::Chat {
            from: id,
            chat: ChatTag::Group("lobby".into()),
            text: "привет, медвед".into(),
            id: 7,
        };
        let back = decode(&encode(&chat)).unwrap();
        match back {
            Message::Chat { chat, text, id, .. } => {
                assert_eq!(text, "привет, медвед");
                assert_eq!(id, 7);
                assert_eq!(chat, ChatTag::Group("lobby".into()));
            }
            _ => panic!("wrong variant"),
        }
        let dm = Message::Chat {
            from: id,
            chat: ChatTag::Personal(other),
            text: "тише".into(),
            id: 8,
        };
        let back = decode(&encode(&dm)).unwrap();
        match back {
            Message::Chat { from, chat, text, id: msg_id } => {
                assert_eq!(from, id);
                assert_eq!(chat, ChatTag::Personal(other));
                assert_eq!(text, "тише");
                assert_eq!(msg_id, 8);
            }
            _ => panic!("wrong variant"),
        }
        // звонок: ring -> ack -> end roundtrip
        for msg in [
            Message::Ring { from: id },
            Message::RingAck { from: other },
            Message::RingEnd { from: id },
        ] {
            let back = decode(&encode(&msg)).unwrap();
            match back {
                Message::Ring { from } => assert_eq!(from, id),
                Message::RingAck { from } => assert_eq!(from, other),
                Message::RingEnd { from } => assert_eq!(from, id),
                _ => panic!("wrong variant"),
            }
        }
    }

    #[test]
    fn founder_vouch_sign_verify_tamper() {
        let target = PeerId::random();
        // Самоподписанный creator-ключ (не root) — отклоняется на первом
        // условии: это и есть нейтрализация старого self-appoint.
        let creator = IdentityKey::generate();
        let fake = FounderVouch::sign(&creator, target, 1);
        assert!(!fake.verify());
        assert_ne!(fake.creator_pub, FOUNDER_ROOT_PUB);

        // Подделка под root-ключ: правильные поля, но чужая sig — не сходится.
        let bad_sig = FounderVouch {
            creator_pub: FOUNDER_ROOT_PUB,
            target,
            ts: 12345,
            level: 1,
            sig: vec![0xAA; 64],
        };
        assert!(!bad_sig.verify());

        // Roundtrip через кадр сохраняет поля (verify уже проверен выше).
        let back = frame_decode::<FounderVouch>(&frame_encode(&bad_sig)).unwrap();
        assert_eq!(back.creator_pub, FOUNDER_ROOT_PUB);
        assert_eq!(back.target, target);
        assert_eq!(back.ts, 12345);
        assert_eq!(back.sig, bad_sig.sig);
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
    fn frame_decode_rejects_bad_sizes() {
        // заголовок заявляет 4 ГиБ — отказ без паники/аллокации
        let f = u32::MAX.to_le_bytes().to_vec();
        assert!(frame_decode::<Message>(&f).is_err());
        // мусор в теле — Err, не паника
        let mut g = 8u32.to_le_bytes().to_vec();
        g.extend_from_slice(&[0xFF; 8]);
        assert!(frame_decode::<Message>(&g).is_err());
        // хвост сверх заявленной длины — строгая длина, Err
        let msg = Message::Ring { from: PeerId::random() };
        let mut h = encode(&msg);
        h.push(0);
        assert!(frame_decode::<Message>(&h).is_err());
        // а нормальный кадр — по-прежнему ок
        assert!(matches!(decode(&encode(&msg)), Ok(Message::Ring { .. })));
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