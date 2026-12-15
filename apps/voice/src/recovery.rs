//! Recovery-код: зашифрованный экспорт/импорт идентичности.
//!
//! Идея: юзер может выгрузить всю свою идентичность (peer.id + CA + leaf)
//! в один код, зашифрованный козырьком. Потерял устройство / поставил
//! заново — вводишь код + козырёк, идентичность восстанавливается.
//!
//! Формат кода: `mc1:` + base64url(MAGIC | salt(16) | nonce(12) | ciphertext)
//! Ключ: Argon2id(козырёк, salt) -> 32 байта -> ChaCha20-Poly1305.
//! Plaintext: повторяющиеся записи (u32 len имени, имя, u32 len данных, данные).

use anyhow::{Context, Result, bail};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;

const PREFIX: &str = "mc1:";
const MAGIC: &[u8] = b"MCREC1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; KEY_LEN]> {
    if passphrase.trim().is_empty() {
        bail!("козырёк пустой");
    }
    // параметры Argon2id: 19 МБ памяти, 2 итерации, 1 поток (дефолт OWASP)
    let params = Params::new(19_456, 2, 1, Some(KEY_LEN))
        .map_err(|_| anyhow::anyhow!("параметры argon2"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; KEY_LEN];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| anyhow::anyhow!("вывод ключа из козырька"))?;
    Ok(key)
}

/// Зашифровать файлы идентичности в recovery-код.
pub fn encrypt(passphrase: &str, files: &[(&str, &[u8])]) -> Result<String> {
    let mut salt = [0u8; SALT_LEN];
    rand::rng().fill_bytes(&mut salt);
    let mut nonce = [0u8; NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce);
    let key = derive_key(passphrase, &salt)?;

    // plaintext: записи (name_len, name, data_len, data)
    let mut plain: Vec<u8> = Vec::new();
    for (name, data) in files {
        plain.extend_from_slice(&(name.len() as u32).to_le_bytes());
        plain.extend_from_slice(name.as_bytes());
        plain.extend_from_slice(&(data.len() as u32).to_le_bytes());
        plain.extend_from_slice(data);
    }

    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|_| anyhow::anyhow!("chacha20"))?;
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), plain.as_slice())
        .map_err(|_| anyhow::anyhow!("шифрование не удалось"))?;

    let mut payload = Vec::with_capacity(MAGIC.len() + SALT_LEN + NONCE_LEN + ct.len());
    payload.extend_from_slice(MAGIC);
    payload.extend_from_slice(&salt);
    payload.extend_from_slice(&nonce);
    payload.extend_from_slice(&ct);
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(payload)))
}

/// Расшифровать recovery-код козырьком.
pub fn decrypt_with(code: &str, passphrase: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let code = code.trim();
    let b64 = code
        .strip_prefix(PREFIX)
        .ok_or_else(|| anyhow::anyhow!("код должен начинаться с `{PREFIX}`"))?;
    let payload = URL_SAFE_NO_PAD
        .decode(b64)
        .context("код не base64 — скопипастил целиком?")?;

    let header_len = MAGIC.len() + SALT_LEN + NONCE_LEN;
    if payload.len() < header_len || &payload[..MAGIC.len()] != MAGIC {
        bail!("код повреждён или от другой версии");
    }
    let salt = &payload[MAGIC.len()..MAGIC.len() + SALT_LEN];
    let nonce = &payload[MAGIC.len() + SALT_LEN..header_len];
    let ct = &payload[header_len..];

    let key = derive_key(passphrase, salt)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|_| anyhow::anyhow!("chacha20"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), ct)
        .map_err(|_| anyhow::anyhow!("расшифровка не удалась — козырёк или код неверные"))?;

    // разбор записей
    let mut files = Vec::new();
    let mut pos = 0usize;
    while pos < plain.len() {
        if pos + 4 > plain.len() {
            bail!("код повреждён (обрезан)");
        }
        let name_len = u32::from_le_bytes(plain[pos..pos + 4].try_into()?) as usize;
        pos += 4;
        if pos + name_len > plain.len() {
            bail!("код повреждён (имя)");
        }
        let name = String::from_utf8(plain[pos..pos + name_len].to_vec())
            .context("битое имя файла в коде")?;
        pos += name_len;
        if pos + 4 > plain.len() {
            bail!("код повреждён (данные)");
        }
        let data_len = u32::from_le_bytes(plain[pos..pos + 4].try_into()?) as usize;
        pos += 4;
        if pos + data_len > plain.len() {
            bail!("код повреждён (данные)");
        }
        files.push((name, plain[pos..pos + data_len].to_vec()));
        pos += data_len;
    }
    if files.is_empty() {
        bail!("код пустой");
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let zero64 = vec![0u8; 64];
        let files: Vec<(&str, &[u8])> = vec![
            ("peer.id", b"deadbeef".as_slice()),
            ("ca.key", b"secret-key".as_slice()),
            ("node.key", zero64.as_slice()),
        ];
        let code = super::encrypt("козырёк-123", &files).expect("encrypt");
        assert!(code.starts_with("mc1:"));
        let out = super::decrypt_with(&code, "козырёк-123").expect("decrypt");
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], ("peer.id".into(), b"deadbeef".to_vec()));
        assert_eq!(out[1], ("ca.key".into(), b"secret-key".to_vec()));
        assert_eq!(out[2].1.len(), 64);
    }

    #[test]
    fn wrong_passphrase_fails() {
        let files: Vec<(&str, &[u8])> = vec![("peer.id", b"abcd".as_slice())];
        let code = super::encrypt("правильный", &files).expect("encrypt");
        assert!(super::decrypt_with(&code, "неправильный").is_err());
    }

    #[test]
    fn empty_passphrase_fails() {
        let files: Vec<(&str, &[u8])> = vec![("peer.id", b"abcd".as_slice())];
        assert!(super::encrypt("   ", &files).is_err());
    }
}