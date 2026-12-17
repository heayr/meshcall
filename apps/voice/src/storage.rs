//! Персистентность: config dir, идентичность, сохранённые настройки.

use crate::*;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use mc_net::{gen_identity, IdentityCerts};
use mc_protocol::identity::IdentityKey;
use mc_protocol::{FounderVouch, Profile};

// ─────────────── сохранённый выбор устройств ───────────────

pub(crate) fn read_saved_device(file: &str) -> Option<String> {
    let path = config_dir().ok()?.join(file);
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn save_device(file: &str, name: Option<&str>) {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(file), name.unwrap_or(""));
    }
}

/// Запись файла с правами 0600 — приватные ключи не должны быть читаемы другим.
pub(crate) fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(data)?;
        std::fs::set_permissions(path, PermissionsExt::from_mode(0o600))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}

/// Публичный профиль из config dir (first.txt / last.txt / phone.txt).
/// None, если все три пусты — тогда в Hello профиль не ходит.
pub(crate) fn load_profile() -> Option<Profile> {
    let first = read_saved_device("first.txt");
    let last = read_saved_device("last.txt");
    let phone = read_saved_device("phone.txt");
    if first.is_none() && last.is_none() && phone.is_none() {
        return None;
    }
    Some(Profile {
        first: first.unwrap_or_default(),
        last: last.unwrap_or_default(),
        phone: phone.unwrap_or_default(),
    })
}

// ─────────────── идентичность / конфиг ───────────────

pub(crate) fn config_dir() -> Result<PathBuf> {
    // MESHCALL_CONFIG_DIR — для тестов нескольких инстансов на одной машине
    if let Some(dir) = std::env::var_os("MESHCALL_CONFIG_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        // Windows: %APPDATA% (Roaming)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        // Windows без APPDATA: %USERPROFILE%\.config
        .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".config")))
        .context("нет HOME/XDG_CONFIG_HOME/APPDATA")?;
    Ok(base.join("meshcall"))
}

/// Постоянная идентичность: ed25519-ключ (id.key) + peer.id (=sha256(pubkey))
/// + CA (ca.crt/ca.key) + leaf (node.crt/node.key).
///
/// Миграция с фазы 2 (случайный peer.id): если id.key нет — генерим новый ключ,
/// peer.id перезаписывается на sha256(pubkey). CA-сертификаты остаются (они не
/// привязаны к peer_id), перегенерируются только если отсутствуют.
pub(crate) fn load_identity() -> Result<(PeerId, IdentityCerts, IdentityKey)> {
    let dir = config_dir()?;
    let id_path = dir.join("peer.id");
    let id_key_path = dir.join("id.key");
    let ca_cert_path = dir.join("ca.crt");
    let ca_key_path = dir.join("ca.key");
    let node_cert_path = dir.join("node.crt");
    let node_key_path = dir.join("node.key");

    // ed25519-ключ: существующий или свежий (миграция/первый запуск).
    let identity_key = match std::fs::read(&id_key_path) {
        Ok(bytes) if bytes.len() == 32 => {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            IdentityKey::from_bytes(&arr)
        }
        _ => {
            let key = IdentityKey::generate();
            std::fs::create_dir_all(&dir)?;
            write_private(&id_key_path, &key.to_bytes())
                .with_context(|| format!("запись {}", id_key_path.display()))?;
            key
        }
    };
    let id = identity_key.peer_id();
    // peer.id всегда синхронен с ключом (иначе ID и подпись разъехались бы).
    std::fs::write(&id_path, id.to_hex())?;

    if ca_cert_path.exists()
        && ca_key_path.exists()
        && node_cert_path.exists()
        && node_key_path.exists()
    {
        return Ok((
            id,
            IdentityCerts {
                ca_cert_der: std::fs::read(&ca_cert_path)?,
                ca_key_der: std::fs::read(&ca_key_path)?,
                leaf_cert_der: std::fs::read(&node_cert_path)?,
                leaf_key_der: std::fs::read(&node_key_path)?,
            },
            identity_key,
        ));
    }

    let certs = gen_identity()?;
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&ca_cert_path, &certs.ca_cert_der)?;
    write_private(&ca_key_path, &certs.ca_key_der)?;
    std::fs::write(&node_cert_path, &certs.leaf_cert_der)?;
    write_private(&node_key_path, &certs.leaf_key_der)?;
    Ok((id, certs, identity_key))
}

/// Ключ основателя с диска (если создан) — None, пока «Создать ключ основателя» не нажато.
pub(crate) fn load_creator_key() -> Option<IdentityKey> {
    let bytes = std::fs::read(config_dir().ok()?.join("creator.key")).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&bytes);
    Some(IdentityKey::from_bytes(&arr))
}

/// Создать и сохранить creator.key — мы становимся основателем.
pub(crate) fn create_creator_key() -> Result<IdentityKey> {
    let dir = config_dir()?;
    let key = IdentityKey::generate();
    std::fs::create_dir_all(&dir)?;
    write_private(&dir.join("creator.key"), &key.to_bytes())
        .with_context(|| "запись creator.key")?;
    Ok(key)
}

/// Выданный нам vouche с диска (vouch.key) — если основатель нас пометил.
pub(crate) fn load_vouch() -> Option<FounderVouch> {
    let bytes = std::fs::read(config_dir().ok()?.join("vouch.key")).ok()?;
    mc_protocol::frame_decode::<FounderVouch>(&bytes).ok()
}

/// Сохранить полученный vouche на диск — переживёт перезапуск.
pub(crate) fn save_vouch(v: &FounderVouch) {
    if let Ok(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = write_private(&dir.join("vouch.key"), &mc_protocol::frame_encode(v));
    }
}

/// Все файлы идентичности из config dir — для recovery-экспорта.
pub(crate) fn identity_files() -> Result<Vec<(String, Vec<u8>)>> {
    let dir = config_dir()?;
    let mut files = Vec::new();
    for name in ["peer.id", "id.key", "ca.crt", "ca.key", "node.crt", "node.key"] {
        files.push((name.to_string(), std::fs::read(dir.join(name))?));
    }
    // creator.key может отсутствовать (основатель не создан) — не ошибка.
    let creator_path = dir.join("creator.key");
    if creator_path.exists() {
        files.push(("creator.key".to_string(), std::fs::read(&creator_path)?));
    }
    Ok(files)
}

/// Записать файлы идентичности из recovery-кода (перезапись config dir).
pub(crate) fn write_identity_files(files: &[(String, Vec<u8>)]) -> Result<()> {
    let dir = config_dir()?;
    std::fs::create_dir_all(&dir)?;
    for (name, data) in files {
        // Allowlist: recovery-код не должен писать файлы за пределами config dir.
        let known = matches!(
            name.as_str(),
            "peer.id" | "id.key" | "ca.crt" | "ca.key" | "node.crt" | "node.key"
                | "creator.key" | "vouch.key"
        );
        if !known {
            bail!("в recovery-коде неизвестный файл «{name}» — импорт отклонён");
        }
        if name.ends_with(".key") {
            write_private(&dir.join(name), data)
                .with_context(|| format!("запись {}", name))?;
        } else {
            std::fs::write(dir.join(name), data)
                .with_context(|| format!("запись {}", name))?;
        }
    }
    Ok(())
}

/// Есть ли устройство с таким именем и нужной способностью (input/output).
pub(crate) fn device_available(name: &str, input: bool, output: bool) -> bool {
    mc_audio::list_devices()
        .iter()
        .any(|(dn, i, o)| dn == name && (input && *i || output && *o))
}

/// Bootstrap-узлы DHT: аргументы --bootstrap + сохранённые в bootstrap.txt.
/// Новые из CLI дописываются в файл — при следующих запусках повторять не надо.
pub(crate) fn load_bootstraps(cli: &[String]) -> Result<Vec<SocketAddr>> {
    let dir = config_dir()?;
    let path = dir.join("bootstrap.txt");
    let mut list: Vec<String> = std::fs::read_to_string(&path)
        .map(|s| {
            s.lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect()
        })
        .unwrap_or_default();
    if !cli.is_empty() {
        for b in cli {
            if !list.contains(b) {
                list.push(b.clone());
            }
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, list.join("\n") + "\n")?;
    }
    list.iter()
        .map(|s| {
            s.parse::<SocketAddr>()
                .with_context(|| format!("битый bootstrap в {}", path.display()))
        })
        .collect()
}

// ─────────────── чаты: chats.json (переживают перезапуск) ───────────────

/// Сохранённая строка чата (JSON в chats.json).
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedLine {
    pub(crate) who: String,
    pub(crate) ts: String,
    pub(crate) system: bool,
    pub(crate) text: String,
    pub(crate) mine: bool,
    /// unix-время отправки — только свои сообщения (окно удаления 60с).
    pub(crate) sent_unix: Option<u64>,
    /// Wire-id — для удаления и удалённого removal.
    pub(crate) msg_id: Option<u64>,
}

/// Сохранённый чат: ключ (ChatId::key) -> unread + строки.
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedChat {
    pub(crate) key: String,
    pub(crate) unread: u32,
    pub(crate) lines: Vec<SavedLine>,
}

/// Загрузить чаты с диска (chats.json). None — файла нет/битый.
pub(crate) fn load_chats_file() -> Option<Vec<SavedChat>> {
    let dir = config_dir().ok()?;
    let bytes = std::fs::read(dir.join("chats.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Сохранить чаты на диск (chats.json). System-чат не сохраняется.
pub(crate) fn save_chats_file(chats: &[SavedChat]) -> anyhow::Result<()> {
    let dir = config_dir()?;
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_vec(chats)?;
    std::fs::write(dir.join("chats.json"), json)?;
    Ok(())
}

// ─────────────── история звонков: calls.json ───────────────

/// Загрузить историю звонков (calls.json). Нет/битый файл — пусто.
pub(crate) fn load_calls_file() -> Vec<CallEntry> {
    let dir = match config_dir() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let Ok(bytes) = std::fs::read(dir.join("calls.json")) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Сохранить историю звонков (calls.json).
pub(crate) fn save_calls_file(calls: &[CallEntry]) -> anyhow::Result<()> {
    let dir = config_dir()?;
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_vec(calls)?;
    std::fs::write(dir.join("calls.json"), json)?;
    Ok(())
}
