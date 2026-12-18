//! Модерация: бан пиров, фильтр имён, обрезка истории чата.

use crate::*;
use mc_protocol::{govban, illicit, profanity};
use std::sync::Arc;
use quinn::Connection;

pub(crate) fn trim_chat(app: &mut App) {
    trim_chat_at(app, app.active_chat);
}

pub(crate) fn trim_chat_at(app: &mut App, idx: usize) {
    if let Some(c) = app.chats.get_mut(idx) {
        if c.lines.len() > CHAT_HISTORY_MAX {
            c.lines.drain(..c.lines.len() - CHAT_HISTORY_MAX);
            // Индексы сдвинулись — выделение сбрасываем.
            if idx == app.active_chat {
                app.selected_line = None;
            }
        }
    }
}

/// Программный бан пира: метим забаненным, рвём соединения, пишем в указанный чат.
/// Возвращает true, если бан первый (чтобы не спамить чат при переподключениях).
pub(crate) fn ban_peer(app: &mut App, peer_id: PeerId, name: &str, reason: &str, chat_idx: usize) -> bool {
    let first_time = app.banned.insert(peer_id);
    if first_time {
        let idx = chat_idx.min(app.chats.len().saturating_sub(1));
        if let Some(c) = app.chats.get_mut(idx) {
            c.lines.push(ChatLine {
                who: "система".into(),
                ts: now_hhmm(),
                system: true,
                text: format!("заблокирован аккаунт «{name}»: {reason}"),
                mine: false,
            sent_at: None,
            sent_unix: None,
            msg_id: None,
            });
        }
        trim_chat_at(app, idx);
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
pub(crate) fn name_blocked(name: &str) -> Option<String> {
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

pub(crate) fn illicit_category_name(c: illicit::IllicitCategory) -> &'static str {
    match c {
        illicit::IllicitCategory::Exploitation => "эксплуатация (детский контент / торговля людьми)",
        illicit::IllicitCategory::Goods => "незаконные товары (наркотики / оружие)",
        illicit::IllicitCategory::Explicit => "откровенный контент",
    }
}
