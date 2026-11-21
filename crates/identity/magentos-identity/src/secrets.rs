//! Envelope encryption of the secrets the identity service stores.
//!
//! Each secret gets its own random data key, which encrypts it with
//! AES-256-GCM; the root key from `MAGENTOS_IDENTITY_SECRET_KEY` wraps the
//! data key. This is the scheme the control plane uses for its connection
//! credentials, with a root key of the identity service's own, so a leak of
//! one service's key exposes nothing of the other.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, OsRng, rand_core::RngCore},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use thiserror::Error;

/// Why a secret could not be sealed or opened.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecretError {
    /// The root key is not base64 of exactly 32 bytes.
    #[error("the root key must be a base64-encoded 32-byte key")]
    InvalidRootKey,
    /// Encryption failed, or the ciphertext does not open with this root key.
    #[error("the secret could not be encrypted or decrypted")]
    Crypto,
}

/// A secret as stored: never the plaintext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedSecret {
    /// The secret, encrypted with its data key.
    pub ciphertext: Vec<u8>,
    /// Nonce of `ciphertext`.
    pub nonce: Vec<u8>,
    /// The data key, encrypted with the root key.
    pub wrapped_key: Vec<u8>,
    /// Nonce of `wrapped_key`.
    pub wrapping_nonce: Vec<u8>,
    /// Version of the root key that wrapped the data key.
    pub key_version: String,
}

/// Seals and opens secrets with the service's root key.
#[derive(Clone)]
pub struct SecretBox {
    root_key: [u8; 32],
    key_version: String,
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SecretBox")
            .field("key_version", &self.key_version)
            .finish_non_exhaustive()
    }
}

impl SecretBox {
    /// Builds a box from a base64-encoded 32-byte root key.
    pub fn from_base64(root_key: &str, key_version: String) -> Result<Self, SecretError> {
        let root_key = STANDARD
            .decode(root_key.trim())
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .ok_or(SecretError::InvalidRootKey)?;
        Ok(Self {
            root_key,
            key_version,
        })
    }

    /// Encrypts `plaintext` under a fresh data key.
    pub fn seal(&self, plaintext: &[u8]) -> Result<SealedSecret, SecretError> {
        let mut data_key = [0_u8; 32];
        let mut nonce = [0_u8; 12];
        let mut wrapping_nonce = [0_u8; 12];
        OsRng.fill_bytes(&mut data_key);
        OsRng.fill_bytes(&mut nonce);
        OsRng.fill_bytes(&mut wrapping_nonce);

        let ciphertext = cipher(&data_key)?
            .encrypt(Nonce::from_slice(&nonce), plaintext)
            .map_err(|_| SecretError::Crypto)?;
        let wrapped_key = cipher(&self.root_key)?
            .encrypt(Nonce::from_slice(&wrapping_nonce), data_key.as_ref())
            .map_err(|_| SecretError::Crypto)?;
        Ok(SealedSecret {
            ciphertext,
            nonce: nonce.to_vec(),
            wrapped_key,
            wrapping_nonce: wrapping_nonce.to_vec(),
            key_version: self.key_version.clone(),
        })
    }

    /// Decrypts a secret this root key sealed.
    pub fn open(&self, sealed: &SealedSecret) -> Result<Vec<u8>, SecretError> {
        let nonce = |bytes: &[u8]| {
            (bytes.len() == 12)
                .then(|| *Nonce::from_slice(bytes))
                .ok_or(SecretError::Crypto)
        };
        let data_key = cipher(&self.root_key)?
            .decrypt(&nonce(&sealed.wrapping_nonce)?, sealed.wrapped_key.as_ref())
            .map_err(|_| SecretError::Crypto)?;
        cipher(&data_key)?
            .decrypt(&nonce(&sealed.nonce)?, sealed.ciphertext.as_ref())
            .map_err(|_| SecretError::Crypto)
    }
}

fn cipher(key: &[u8]) -> Result<Aes256Gcm, SecretError> {
    Aes256Gcm::new_from_slice(key).map_err(|_| SecretError::Crypto)
}

#[cfg(test)]
mod tests {
    use super::{SecretBox, SecretError};

    fn secret_box(key: &str) -> SecretBox {
        SecretBox::from_base64(key, "v1".to_owned()).unwrap()
    }

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    const OTHER_KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

    #[test]
    fn a_sealed_secret_opens_with_its_root_key_only() {
        let sealed = secret_box(KEY).seal(b"signing key").unwrap();

        assert_ne!(sealed.ciphertext, b"signing key");
        assert_eq!(sealed.key_version, "v1");
        assert_eq!(secret_box(KEY).open(&sealed).unwrap(), b"signing key");
        assert_eq!(
            secret_box(OTHER_KEY).open(&sealed),
            Err(SecretError::Crypto)
        );
    }

    #[test]
    fn a_root_key_of_the_wrong_size_is_refused() {
        assert_eq!(
            SecretBox::from_base64("c2hvcnQ=", "v1".to_owned()).unwrap_err(),
            SecretError::InvalidRootKey
        );
    }

    #[test]
    fn debug_output_never_shows_the_root_key() {
        assert_eq!(
            format!("{:?}", secret_box(KEY)),
            r#"SecretBox { key_version: "v1", .. }"#
        );
    }
}
