//! Протокол ретранслятора: конверты клиент <-> сервер VPS (WebSocket, bincode).
//!
//! Сервер маршрутизирует только по `to` (peer id) и широковещательным кадрам,
//! не вникая в содержимое (там те же Wire::Message, что ходят по QUIC).
//!
//! Auth — nonce-challenge: при подключении сервер шлёт `Nonce`(32 байта),
//! клиент отвечает `Register { peer_id, pubkey, sig, nonce }`, где
//! `sig = identity_key.sign(peer_id || nonce)`. Сервер проверяет:
//!   1. `sha256(pubkey) == peer_id`;
//!   2. `IdentityKey::verify(pubkey, peer_id||nonce, sig)`.
//! Без секретного ключа никто не зарегистрируется под чужим peer_id, и
//! повторный Register из другой сессии невалиден (nonce другой).
//!
//! Фрейминг: WebSocket-сообщение = bincode-конверт целиком (границы сообщений
//! даёт сам WS, length-префикс не нужен).

use anyhow::{Result, bail};
use bincode::Options;
use mc_protocol::identity::IdentityKey;
use mc_protocol::PeerId;
use serde::{Deserialize, Serialize};

/// Клиент -> сервер.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RelayCtl {
    /// Регистрация после Nonce; `sig` — подпись над `peer_id || nonce`.
    Register {
        peer_id: PeerId,
        pubkey: [u8; 32],
        sig: Vec<u8>,
        nonce: [u8; 32],
    },
    /// Кадр (bincode Wire::Message). `to = None` — broadcast всем, кроме
    /// отправителя (hello, групповые сообщения, resend_hellos).
    Data { to: Option<PeerId>, frame: Vec<u8> },
    /// Авторизация основателя (после Register): сервер сверяет `secret`
    /// с MC_FOUNDER_SECRET (constant-time) и, если совпало, подписывает
    /// vouche root-ключом и шлёт FounderResult.
    FounderAuth { secret: String, name: String },
    /// Запрос на верификацию пользователя (только модератор/основатель).
    /// `target` — пир, которому выдаём уровень; `level` — 1 (пользователь)
    /// или 2 (модератор). Сервер проверяет права отправителя.
    VerifyUser { target: PeerId, level: u8 },
    /// Запрос уровня верификации своего аккаунта (сервер отвечает MyVerification).
    CheckMyVerification,
    /// Создать аккаунт: `name` (3..32, без пробелов) + `pass` (6..128).
    /// Сервер хранит argon2id-хеш + соль, привязывает текущий peer_id.
    /// Ответ — AccountResult (соль нужна клиенту для вывода ключа истории).
    CreateAccount { name: String, pass: String },
    /// Войти в аккаунт (привязка peer_id; один аккаунт — много устройств).
    /// Ответ — AccountResult (соль возвращается и при логине — новый устройство
    /// выводит тот же ключ истории).
    LoginAccount { name: String, pass: String },
    /// Сменить ник привязанного аккаунта; другие устройства аккаунта
    /// получают AccountEvent.
    SetNickname { nickname: String },
    /// Верифицировать аккаунт по имени (верifier: уровень ≥2; уровень 2 —
    /// только основатель). Ответ — AccountResult.
    VerifyAccount { name: String, level: u8 },
    /// Сгенерировать одноразовый код-приглашение. Отправитель — привязанный
    /// аккаунт уровнем ≥1 (верифицированный). Ответ — InviteIssued { code }.
    IssueInvite,
    /// Активировать код-приглашение: сервер гасит код (одноразовый) и даёт
    /// уровень 1 аккаунту заявителя. Ответ — InviteRedeemed.
    RedeemInvite { code: String },
    /// Заявка основателю на верификацию (имя/фамилия/телефон/email).
    /// Сервер привязывает имя аккаунта заявителя, хранит заявку и пушит её
    /// онлайн-основателям. Ответ — VerifyRequestResult.
    RequestVerification {
        name: String,
        surname: String,
        phone: String,
        email: String,
    },
    /// Список заявок на верификацию (только основатель). Ответ — VerifyRequests.
    ListVerifyRequests,
    /// Пуш E2EE-истории чатов: каждый элемент — шифртекст-блоб
    /// (nonce 12 + ChaCha20Poly1305); seq/ts назначает сервер.
    /// Клиент чанкует так, чтобы конверт влез в MAX_RELAY_LEN.
    SyncPush { items: Vec<Vec<u8>> },
    /// Выбрать историю после курсора (страница ограничена; ответ всегда
    /// SyncHistory, возможно пустой — пагинация останавливается по пустому).
    SyncFetch { after_seq: u64 },
}

/// Одна запись E2EE-истории чатов. `ct` — шифртекст (nonce 12 +
/// ChaCha20Poly1305); сервер не знает ключ (выводится из пароля) и только
/// хранит блобы. seq/ts назначает сервер при SyncPush.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncItem {
    pub seq: u64,
    pub ts: u64,
    pub ct: Vec<u8>,
}

/// Заявка на верификацию (форма «прямой запрос основателю»: имя/фамилия/
/// телефон/email + привязанный аккаунт заявителя). `resolved` — основатель
/// уже верифицировал аккаунт через VerifyAccount.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyRequest {
    pub id: u64,
    /// имя аккаунта заявителя (ключ нижнего регистра)
    pub account: String,
    pub peer_id: PeerId,
    pub name: String,
    pub surname: String,
    pub phone: String,
    pub email: String,
    pub ts: u64,
    pub resolved: bool,
}

/// Сервер -> клиент.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RelayEvent {
    /// Нонс на подключении: ответить Register'ом.
    Nonce { nonce: [u8; 32] },
    /// Регистрация прошла (в т.ч. после reconnect — сервер заменил сессию).
    Registered,
    /// Кадр от аутентифицированного пира (`from` — peer id отправителя).
    Data { from: PeerId, frame: Vec<u8> },
    /// Получатель был оффлайн на момент отправки (не зарегистрирован).
    /// Клиент игнорирует, если QUIC-соединение с ним живо (устаревшее событие).
    Offline { to: PeerId },
    /// Ответ на FounderAuth: `vouch = Some` при успехе, иначе `reason`.
    FounderResult {
        vouch: Option<mc_protocol::FounderVouch>,
        reason: Option<String>,
    },
    /// Ответ на VerifyUser: `success = true` если верификация прошла,
    /// иначе `reason` с описанием ошибки.
    VerificationResult {
        target: PeerId,
        level: u8,
        success: bool,
        reason: Option<String>,
    },
    /// Уровень верификации своего аккаунта (ответ на CheckMyVerification).
    MyVerification { level: u8 },
    /// Итог CreateAccount/LoginAccount/SetNickname/VerifyAccount.
    /// `salt` возвращается при успехе (нужен для вывода ключа истории на
    /// новых устройствах); при отказе — reason.
    AccountResult {
        ok: bool,
        name: String,
        nickname: String,
        level: u8,
        salt: [u8; 16],
        reason: Option<String>,
    },
    /// Аккаунт изменился (ник/уровень) — другим онлайн-устройствам аккаунта.
    AccountEvent { name: String, nickname: String, level: u8 },
    /// Запись отклонена гейтом: Chat/Delete от неверифицированного пира
    /// без привязанного аккаунта с уровнем ≥1.
    Denied { reason: String },
    /// Ответ на SyncFetch: записи истории после курсора (возможно пустой).
    SyncHistory { items: Vec<SyncItem> },
    /// Fan-out истории: новое запись, запушенную одним устройством аккаунта —
    /// сразу другим онлайн-устройствам (реалтайм-синхронизация чатов).
    SyncPushed { items: Vec<SyncItem> },
    /// Код-приглашения сгенерирован (ответ на IssueInvite): `code` пуст при
    /// отказе, `reason` — текст отказа.
    InviteIssued { code: String, reason: Option<String> },
    /// Итог активации кода-приглашения (RedeemInvite): ok либо reason.
    InviteRedeemed { ok: bool, reason: Option<String> },
    /// Итог заявки основателю (RequestVerification): ok либо reason.
    VerifyRequestResult { ok: bool, reason: Option<String> },
    /// Заявки на верификацию (ListVerifyRequests + пуш онлайн-основателям).
    VerifyRequests { items: Vec<VerifyRequest> },
}

/// Лимит конверта: QUIC-кадр (64 КиБ) + накладные расходы конверта.
pub const MAX_RELAY_LEN: usize = mc_protocol::MAX_FRAME_LEN + 4096;

/// Клиент-side: собрать Register (подпись над peer_id||nonce) и закодировать.
pub fn register_frame(key: &IdentityKey, peer_id: PeerId, nonce: [u8; 32]) -> Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(64);
    payload.extend_from_slice(&peer_id.0);
    payload.extend_from_slice(&nonce);
    let sig = key.sign(&payload);
    encode(&RelayCtl::Register {
        peer_id,
        pubkey: key.public(),
        sig: sig.to_bytes().to_vec(),
        nonce,
    })
}

pub fn encode(e: &RelayCtl) -> Result<Vec<u8>> {
    let b = bincode::serialize(e)?;
    if b.len() > MAX_RELAY_LEN {
        bail!("relay envelope too big: {}", b.len());
    }
    Ok(b)
}

/// Сервер-side: закодировать событие (None — не влезло в лимит).
pub fn encode_event(e: &RelayEvent) -> Option<Vec<u8>> {
    bincode::serialize(e).ok().filter(|b| b.len() <= MAX_RELAY_LEN)
}

pub fn decode_ctl(bytes: &[u8]) -> Result<RelayCtl> {
    bounded_deserialize(bytes)
}

pub fn decode_event(bytes: &[u8]) -> Result<RelayEvent> {
    bounded_deserialize(bytes)
}

fn bounded_deserialize<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_RELAY_LEN {
        bail!("relay envelope too big: {}", bytes.len());
    }
    let opts = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(MAX_RELAY_LEN as u64);
    Ok(opts.deserialize(bytes)?)
}