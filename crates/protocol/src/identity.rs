//! Идентичность meshcall: ed25519-ключ как основа PeerId и подпись анонсов.
//!
//! PeerId = sha256(ed25519 pubkey). ID нельзя подделать (нужен секретный ключ)
//! и не меняется между сессиями. Анонсы DHT подписываются ключом пира,
//! получатель проверяет подпись + что ключ соответствует peer_id в записи.

use anyhow::{Result, bail};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

/// Секретный ed25519-ключ (32 байта). Хранится на устройстве в priv_key.
#[derive(Clone)]
pub struct IdentityKey {
    signing: SigningKey,
}

impl IdentityKey {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::Rng::fill(&mut rand::rng(), &mut bytes);
        Self {
            signing: SigningKey::from_bytes(&bytes),
        }
    }

    pub fn from_bytes(b: &[u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(b),
        }
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        *self.signing.as_bytes()
    }

    pub fn public(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    /// PeerId = sha256(pubkey). Детерминирован: из одного ключа всегда один ID.
    pub fn peer_id(&self) -> super::PeerId {
        super::PeerId(Sha256::digest(self.public()).into())
    }

    pub fn sign(&self, msg: &[u8]) -> ed25519_dalek::Signature {
        self.signing.sign(msg)
    }

    pub fn verify(pubkey: &[u8; 32], msg: &[u8], sig: &ed25519_dalek::Signature) -> Result<()> {
        let vk = VerifyingKey::from_bytes(pubkey)
            .map_err(|_| anyhow::anyhow!("невалидный ed25519 pubkey"))?;
        vk.verify_strict(msg, sig)
            .map_err(|_| anyhow::anyhow!("невалидная подпись"))
    }
}

/// Что подписывается в анонсе DHT: весь публичный контент записи.
/// Порядок полей фиксирован — подписывать можно и после bincode-декодирования.
pub fn announce_payload(
    peer_id: &super::PeerId,
    ip: &[u8],
    quic_port: u16,
    ca_cert: &[u8],
    expires_unix: u64,
) -> Vec<u8> {
    let mut p = Vec::with_capacity(4 + 4 + 32 + ip.len() + 2 + ca_cert.len() + 8);
    p.extend_from_slice(b"mc-announce-v1");
    p.extend_from_slice(&peer_id.0);
    p.extend_from_slice(&(ip.len() as u32).to_le_bytes());
    p.extend_from_slice(ip);
    p.extend_from_slice(&quic_port.to_be_bytes());
    p.extend_from_slice(&(ca_cert.len() as u32).to_le_bytes());
    p.extend_from_slice(ca_cert);
    p.extend_from_slice(&expires_unix.to_be_bytes());
    p
}

/// Подписанный анонс: запись + pubkey (32) + подпись (64 байт, Vec для serde).
/// verify() проверяет и подпись, и что pubkey соответствует peer_id записи.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignedAnnounce {
    pub record: super::DhtRecord,
    pub pubkey: [u8; 32],
    pub sig: Vec<u8>,
}

impl SignedAnnounce {
    pub fn sign(key: &IdentityKey, record: &super::DhtRecord) -> Self {
        let payload = announce_payload(
            &record.peer_id,
            &record.ip,
            record.quic_port,
            &record.ca_cert,
            record.expires_unix,
        );
        let sig = key.sign(&payload);
        Self {
            record: record.clone(),
            pubkey: key.public(),
            sig: sig.to_bytes().to_vec(),
        }
    }

    pub fn verify(&self) -> Result<()> {
        // PeerId = sha256(pubkey). Проверям, что подпись сделана ключом,
        // чей sha256 совпадает с peer_id записи (иначе чужой ключ не выдаст себя за другого).
        let expected_id = super::PeerId(Sha256::digest(self.pubkey).into());
        if expected_id != self.record.peer_id {
            bail!("peer_id записи не совпадает с pubkey подписанта");
        }
        if self.sig.len() != 64 {
            bail!("невалиная длина подписи");
        }
        let mut sig_bytes = [0u8; 64];
        sig_bytes.copy_from_slice(&self.sig);
        let payload = announce_payload(
            &self.record.peer_id,
            &self.record.ip,
            self.record.quic_port,
            &self.record.ca_cert,
            self.record.expires_unix,
        );
        IdentityKey::verify(&self.pubkey, &payload, &ed25519_dalek::Signature::from_bytes(&sig_bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DhtRecord, PeerId};

    fn test_record(peer_id: PeerId) -> DhtRecord {
        DhtRecord {
            peer_id,
            ip: vec![127, 0, 0, 1],
            quic_port: 4433,
            ca_cert: vec![0xde, 0xad, 0xbe, 0xef],
            expires_unix: 1_900_000_000,
        }
    }

    #[test]
    fn peer_id_deterministic_from_key() {
        let key = IdentityKey::from_bytes(&[7u8; 32]);
        let id1 = key.peer_id();
        let id2 = IdentityKey::from_bytes(&[7u8; 32]).peer_id();
        assert_eq!(id1, id2);
        // другой ключ — другой ID (коллизий sha256 нет)
        assert_ne!(id1, IdentityKey::generate().peer_id());
        // roundtrip байт ключа
        let k = IdentityKey::generate();
        assert_eq!(IdentityKey::from_bytes(&k.to_bytes()).peer_id(), k.peer_id());
    }

    #[test]
    fn signed_announce_roundtrip_and_tamper() {
        let key = IdentityKey::generate();
        let rec = test_record(key.peer_id());
        let signed = SignedAnnounce::sign(&key, &rec);
        assert!(signed.verify().is_ok());
        // bincode roundtrip
        let frame = crate::frame_encode(&signed);
        let back: SignedAnnounce = crate::frame_decode(&frame).unwrap();
        assert_eq!(back.record, rec);
        assert!(back.verify().is_ok());
        // подмена port — подпись ломается
        let mut tampered = signed.clone();
        tampered.record.quic_port = 9999;
        assert!(tampered.verify().is_err());
        // чужой ключ не подписывает чужой id: pubkey из другого ключа
        let other = IdentityKey::generate();
        let fraud = SignedAnnounce {
            record: rec.clone(),
            pubkey: other.public(),
            sig: other
                .sign(&announce_payload(
                    &rec.peer_id,
                    &rec.ip,
                    rec.quic_port,
                    &rec.ca_cert,
                    rec.expires_unix,
                ))
                .to_bytes()
                .to_vec(),
        };
        // подпись валидна, но pubkey != peer_id записи -> отклоняем
        assert!(fraud.verify().is_err());
    }
}