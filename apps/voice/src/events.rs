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

pub(crate) static EVENTS: OnceLock<broadcast::Sender<MeshEvent>> = OnceLock::new();

pub(crate) fn emit(ev: MeshEvent) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.send(ev);
    }
}
