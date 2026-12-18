//! События mesh -> UI/CLI: единая broadcast-шина.

use crate::*;
use mc_protocol::{ChatTag, Profile};
use std::sync::OnceLock;
use tokio::sync::broadcast;

// ─────────────── события mesh -> UI/CLI ───────────────

#[derive(Clone, Debug)]
pub(crate) enum MeshEvent {
    Chat { from: PeerId, chat: ChatTag, text: String, id: u64 },
    /// Пир удалил своё сообщение (первая минута) — выкинуть копию.
    Deleted { from: PeerId, chat: ChatTag, id: u64 },
    /// Наше личное сообщение дошло до получателя (Ack) — одна галочка.
    Acked { id: u64 },
    /// Пир прочитал до <id> в <chat> (watermark Read) — вторая галочка.
    ReadReceipt { from: PeerId, chat: ChatTag, id: u64 },
    /// Пир — основатель: валидный vouche пришёл в Hello.
    FounderVouch { peer_id: PeerId },
    /// Ответ VPS на вход как основатель (FounderAuth): ok + текст для UI.
    FounderAuthResult { ok: bool, note: String },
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
    /// Relay сказал «пир оффлайн», но QUIC-коннект к нему есть (возможно,
    /// мёртвый). Тост при исходящем звонке — быстрый фидбек вместо 30с.
    PeerOffline { peer_id: PeerId },
    Voice { from: PeerId },
    MicLevel(f32),
    /// Входящий звонок (Ring): рингтон + UI «Ответить/Отклонить».
    Ring { from: PeerId },
    /// Звонок принят (RingAck): обе стороны в режиме звонка.
    /// via_relay — ack пришёл через relay-ветку: QUIC-коннекты могли
    /// «умереть» (Doze/NAT), медиа нужно вести через relay.
    RingAck { from: PeerId, via_relay: bool },
    /// Звонок закончен/отклонён (RingEnd или пир отключился).
    RingEnd { from: PeerId },
    /// Входящий видеозвонок (VideoRing).
    RingVideo { from: PeerId },
    /// Очередной восстановленный видеокадр собеседника (JPEG).
    VideoFrame { from: PeerId, seq: u32, bytes: Vec<u8> },
    /// Локальный видеокадр (для превью в углу экрана звонка).
    LocalVideo { seq: u32, bytes: Vec<u8> },
    /// Собеседник включил/выключил видео.
    VideoState { from: PeerId, on: bool },
    /// Результат верификации пользователя (ответ на VerifyUser).
    VerificationResult {
        target: PeerId,
        level: u8,
        success: bool,
        reason: Option<String>,
    },
    /// Уровень верификации своего аккаунта (ответ на CheckMyVerification или при регистрации).
    MyVerification { level: u8 },
    /// Регистрация на relay завершена — авто-логин в аккаунт (account.txt).
    Registered,
    /// Итог аккаунт-операции (Create/Login/SetNickname/VerifyAccount).
    /// `salt` — при успехе (ключ истории); VerifyAccount отвечает salt=[0;16]
    /// и именем ЦЕЛИ (своё состояние не трогать).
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
    /// Запись отклонена гейтом relay (аккаунт не верифицирован).
    Denied { reason: String },
    /// Страница E2EE-истории (шифртекст блобы; расшифровка на сайте UI).
    SyncHistory { items: Vec<mc_relay::SyncItem> },
    /// Fan-out истории: запись, запушенную другим устройством аккаунта —
    /// мержим, но курсор пагинации не трогаем (иначе прыжок seq пропустит
    /// страницы, ещё не выкачанные этим устройством).
    SyncPushed { items: Vec<mc_relay::SyncItem> },
    /// Код-приглашение сгенерирован (ответ на IssueInvite): пустой код —
    /// отказ, reason — текст отказа.
    InviteIssued { code: String, reason: Option<String> },
    /// Итог активации кода-приглашения (RedeemInvite): ok либо reason.
    InviteRedeemed { ok: bool, reason: Option<String> },
    /// Итог заявки основателю (RequestVerification): ok либо reason.
    VerifyRequestResult { ok: bool, reason: Option<String> },
    /// Список заявок на верификацию (ListVerifyRequests + пуш основателям).
    VerifyRequests { items: Vec<mc_relay::VerifyRequest> },
    /// QR-код отсканирован камерой (Android, онбординг): текст из кадра.
    QrScanned { text: String },
    /// Статус/ошибка QR-скана из Android-камеры (онбординг).
    QrStatus { text: String },
    /// Пользователь нажал «Отмена» в оверлее QR-скана.
    QrCancel,
}

pub(crate) static EVENTS: OnceLock<broadcast::Sender<MeshEvent>> = OnceLock::new();

pub(crate) fn emit(ev: MeshEvent) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(ev);
    }
}
