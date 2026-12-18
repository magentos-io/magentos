use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

use crate::{Context, CryptoError};

const VERSION: u8 = 1;
const NONCE: usize = 24;

/// A 256-bit key that wipes itself when dropped.
#[derive(Clone)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl DataKey {
    /// A fresh random key.
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let key = Self(Zeroizing::new(bytes));
        bytes.zeroize();
        key
    }

    /// A key from 32 bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The key's bytes, for wrapping it with another key.
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(..)")
    }
}

/// Encrypted, authenticated bytes bound to a [`Context`].
///
/// Layout: `version (1) ‖ nonce (24) ‖ ciphertext+tag`. The version lets a
/// later algorithm be a new format rather than a migration.
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope(Vec<u8>);

impl Envelope {
    /// Seals `plaintext` under `key`, bound to `context`.
    pub fn seal(key: &DataKey, context: &Context, plaintext: &[u8]) -> Self {
        let mut nonce = [0u8; NONCE];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let cipher = XChaCha20Poly1305::new(key.expose().into());
        let body = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: context.bytes(),
                },
            )
            .expect("encrypting in memory cannot fail");
        let mut out = Vec::with_capacity(1 + NONCE + body.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&body);
        Self(out)
    }

    /// Opens an envelope sealed for the same key and context.
    pub fn open(
        &self,
        key: &DataKey,
        context: &Context,
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        let (&version, rest) = self.0.split_first().ok_or(CryptoError::Malformed)?;
        if version != VERSION {
            return Err(CryptoError::Version(version));
        }
        if rest.len() < NONCE + 16 {
            return Err(CryptoError::Malformed);
        }
        let (nonce, body) = rest.split_at(NONCE);
        XChaCha20Poly1305::new(key.expose().into())
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: context.bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| CryptoError::Open)
    }

    /// The bytes to store or send.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// An envelope from stored bytes; it is checked when opened.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

impl std::fmt::Debug for Envelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Envelope({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_binds_to_context() {
        let key = DataKey::generate();
        let context = Context::new("io.magentos.secret").with("A").with("1");
        let sealed = Envelope::seal(&key, &context, b"hunter2");
        assert_eq!(&*sealed.open(&key, &context).unwrap(), b"hunter2");

        let renamed = Context::new("io.magentos.secret").with("B").with("1");
        assert_eq!(sealed.open(&key, &renamed), Err(CryptoError::Open));
        assert_eq!(
            sealed.open(&DataKey::generate(), &context),
            Err(CryptoError::Open)
        );
    }

    #[test]
    fn rejects_tampering_and_unknown_versions() {
        let key = DataKey::generate();
        let context = Context::new("d");
        let mut bytes = Envelope::seal(&key, &context, b"x").as_bytes().to_vec();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert_eq!(
            Envelope::from_bytes(bytes.clone()).open(&key, &context),
            Err(CryptoError::Open)
        );
        bytes[0] = 9;
        assert_eq!(
            Envelope::from_bytes(bytes).open(&key, &context),
            Err(CryptoError::Version(9))
        );
        assert_eq!(
            Envelope::from_bytes(vec![1, 2]).open(&key, &context),
            Err(CryptoError::Malformed)
        );
    }

    #[test]
    fn context_parts_do_not_run_together() {
        assert_ne!(
            Context::new("d").with("ab").with("c"),
            Context::new("d").with("a").with("bc")
        );
    }

    #[test]
    fn debug_shows_no_key_bytes() {
        assert_eq!(format!("{:?}", DataKey::generate()), "DataKey(..)");
    }
}
