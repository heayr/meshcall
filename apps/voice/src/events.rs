//! События mesh -> UI/CLI. Единая шина broadcast для подписки iced.

use mc_protocol::PeerId;
use std::sync::OnceLock;
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub enum MeshEvent {
    Chat { from: PeerId, chat: mc_protocol::ChatTag, text: String, id: u64 },
    /// Пир удалил своё сообщение (первая минута) — выкинуть копию.
    Deleted { from: PeerId, chat: mc_protocol::ChatTag, id: u64 },
    /// Пир — основатель: валидный vouche пришёл в Hello.
    FounderVouch { peer_id: PeerId },
    PeerJoined {
        peer_id: PeerId,
        name: String,
        profile: Option<mc_protocol::Profile>,
    },
    /// Пир сменил имя/профиль (повторный hello) — обновляем в списке.
    PeerRenamed {
        peer_id: PeerId,
        name: String,
        profile: Option<mc_protocol::Profile>,
    },
    PeerLeft { peer_id: PeerId },
    Voice { from: PeerId },
    MicLevel(f32),
    /// Вcoming звонок (Ring): рингтон + UI «Ответить/Отклонить».
    Ring { from: PeerId },
    /// Звонок принят (RingAck): обе стороны в режиме звонка.
    RingAck { from: PeerId },
    /// Звонок закончен/отклонён (RingEnd или пир отключился).
    RingEnd { from: PeerId },
}

pub static EVENTS: OnceLock<broadcast::Sender<MeshEvent>> = OnceLock::new();

/// Инициализировать шину событий (вызывается один раз при старте Mesh).
pub fn init_events() {
    let (tx, _rx) = broadcast::channel(128);
    let _ = EVENTS.set(tx);
}

/// Подписаться на события (возвращает None, если шина ещё не инициализирована).
pub fn subscribe_events() -> Option<broadcast::Receiver<MeshEvent>> {
    EVENTS.get().map(|tx| tx.subscribe())
}

/// Послать событие в шину (нет — quietly игнорируем, если шина не готова).
pub fn emit(ev: MeshEvent) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(ev);
    }
}