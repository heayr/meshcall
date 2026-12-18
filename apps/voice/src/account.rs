//! Аккаунты: креды (account.txt), вывод E2EE-ключа истории, шифровка записей.
//!
//! Один аккаунт — все устройства: имя+пароль хранятся локально (account.txt,
//! 0600), ключ истории выводится argon2id из пароля+соли (соль даёт relay,
//! возвращается при create/login). Relay хранит только шифртекст — ключа не видит.
//! Параметры argon2id зеркалят recovery.rs (те же константы OWASP).

use crate::*;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;

const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

/// Локальные креды аккаунта (account.txt: имя \n пароль).
#[derive(Clone, Debug)]
pub(crate) struct AccountCreds {
    pub(crate) name: String,
    pub(crate) pass: String,
}

// ─────────────── валидация (зеркалит relay) ───────────────

/// Имя аккаунта: 3..32 символов, без пробелов.
pub(crate) fn valid_name(name: &str) -> bool {
    let n = name.trim();
    let len = n.chars().count();
    (3..=32).contains(&len) && !n.chars().any(char::is_whitespace)
}

/// Пароль: 6..128 символов.
pub(crate) fn valid_pass(pass: &str) -> bool {
    let len = pass.chars().count();
    (6..=128).contains(&len)
}

/// Ник: 1..32 символа после trim, без переводов строки.
pub(crate) fn valid_nick(nick: &str) -> bool {
    let n = nick.trim();
    let len = n.chars().count();
    !n.is_empty() && (1..=32).contains(&len) && !n.contains('\n')
}

// ─────────────── локальное хранение ───────────────

/// Прочитать account.txt; None — нет аккаунта или файл битый.
pub(crate) fn load_account() -> Option<AccountCreds> {
    let path = config_dir().ok()?.join("account.txt");
    let s = std::fs::read_to_string(path).ok()?;
    let mut lines = s.lines();
    let name = lines.next()?.trim().to_string();
    let pass = lines.next()?.trim().to_string();
    if name.is_empty() || pass.is_empty() {
        None
    } else {
        Some(AccountCreds { name, pass })
    }
}

/// Сохранить account.txt (0600 — пароль не должен читаться другими).
pub(crate) fn save_account(name: &str, pass: &str) {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let data = format!("{name}\n{pass}\n");
        let _ = write_private(&dir.join("account.txt"), data.as_bytes());
    }
}

/// Удалить account.txt (выход из аккаунта / неудачный авто-логин).
pub(crate) fn clear_account() {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::remove_file(dir.join("account.txt"));
    }
}

// ─────────────── ключ истории ───────────────

/// Вывести ключ E2EE-истории: argon2id(пароль + соль relay).
/// Параметры — как в recovery.rs (19 МБ, 2 итерации, 1 поток).
pub(crate) fn derive_account_key(pass: &str, salt: &[u8; SALT_LEN]) -> Option<[u8; KEY_LEN]> {
    let params = Params::new(19_456, 2, 1, Some(KEY_LEN)).ok()?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; KEY_LEN];
    argon2
        .hash_password_into(pass.as_bytes(), salt, &mut key)
        .ok()?;
    Some(key)
}

// ─────────────── записи истории (E2EE) ───────────────

/// Одна запись истории: чат + авторы + текст + wire-id (дедуп).
/// Сериализация — вручную (LE), в voice нет bincode.
#[derive(Clone, Debug)]
pub(crate) struct SyncEntry {
    /// Ключ чата (ChatId::key): dm:<hex> / group:<code>.
    pub(crate) chat_key: String,
    /// Отображаемое имя автора.
    pub(crate) who: String,
    pub(crate) text: String,
    /// Wire-id сообщения — дедуп при слиянии истории.
    pub(crate) msg_id: Option<u64>,
    /// Unix-время отправки.
    pub(crate) ts: u64,
    /// Своё сообщение (для отрисовки справа).
    pub(crate) mine: bool,
    /// Peer-id отправителя (hex): ключ чата device-local — на другом устройстве
    /// аккаунта он может указывать на него самого; по `from` DM переназначается.
    pub(crate) from: String,
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn take_str(buf: &[u8], pos: &mut usize) -> Option<String> {
    if *pos + 4 > buf.len() {
        return None;
    }
    let len = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().ok()?) as usize;
    *pos += 4;
    if *pos + len > buf.len() {
        return None;
    }
    let s = String::from_utf8(buf[*pos..*pos + len].to_vec()).ok()?;
    *pos += len;
    Some(s)
}

/// Зашифровать запись: nonce(12) + ChaCha20Poly1305(plain).
pub(crate) fn encrypt_entry(key: &[u8; KEY_LEN], entry: &SyncEntry) -> Vec<u8> {
    let mut plain: Vec<u8> = Vec::new();
    put_str(&mut plain, &entry.chat_key);
    put_str(&mut plain, &entry.who);
    put_str(&mut plain, &entry.text);
    match entry.msg_id {
        None => plain.push(0),
        Some(id) => {
            plain.push(1);
            plain.extend_from_slice(&id.to_le_bytes());
        }
    }
    plain.extend_from_slice(&entry.ts.to_le_bytes());
    plain.push(if entry.mine { 1 } else { 0 });
    put_str(&mut plain, &entry.from);

    let mut nonce = [0u8; NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce);
    let cipher = ChaCha20Poly1305::new_from_slice(key).expect("key: 32 байта");
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), plain.as_slice())
        .expect("шифрование записи");
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// Расшифровать запись; None — чужой ключ/битый блоб (пропускаем молча).
pub(crate) fn decrypt_entry(key: &[u8; KEY_LEN], ct: &[u8]) -> Option<SyncEntry> {
    if ct.len() < NONCE_LEN + 16 {
        return None;
    }
    let (nonce, boxed) = ct.split_at(NONCE_LEN);
    let cipher = ChaCha20Poly1305::new_from_slice(key).ok()?;
    let plain = cipher.decrypt(Nonce::from_slice(nonce), boxed).ok()?;

    let mut pos = 0usize;
    let chat_key = take_str(&plain, &mut pos)?;
    let who = take_str(&plain, &mut pos)?;
    let text = take_str(&plain, &mut pos)?;
    if pos >= plain.len() {
        return None;
    }
    let msg_id = match plain[pos] {
        0 => None,
        1 => {
            if pos + 9 > plain.len() {
                return None;
            }
            Some(u64::from_le_bytes(
                plain[pos + 1..pos + 9].try_into().ok()?,
            ))
        }
        _ => return None,
    };
    // flag(1) + wire-id(8) — сдвиг на все 9 байт (было +1: ts/mine читались
    // из байтов wire-id → мусорный ts и false у mine).
    pos += 9;
    if pos + 8 > plain.len() {
        return None;
    }
    let ts = u64::from_le_bytes(plain[pos..pos + 8].try_into().ok()?);
    pos += 8;
    if pos >= plain.len() {
        return None;
    }
    let mine = plain[pos] == 1;
    // Старые блобы (без `from`) — поле пустое.
    let from = take_str(&plain, &mut pos).unwrap_or_default();
    Some(SyncEntry { chat_key, who, text, msg_id, ts, mine, from })
}

/// Unix-время как "HH:MM" (локально) — для слитой истории.
pub(crate) fn unix_hhmm(ts: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp(ts as i64)
        .map(|dt| {
            dt.to_offset(
                time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC),
            )
        })
        .map(|dt| format!("{:02}:{:02}", dt.hour(), dt.minute()))
        .unwrap_or_default()
}