//! Anonymous sealed boxes in libsodium's format (`crypto_box_seal`), which
//! GitHub requires for the secrets Magentos pushes to it: the sender makes a
//! one-use key pair, and only the holder of the recipient's private key can
//! open the result. Unlike [`crate::seal_to`] this format is fixed by the
//! other side, so it carries no context and no Magentos envelope.

use crypto_box::{PublicKey, SecretKey};

use crate::CryptoError;

/// Seals `plaintext` to `recipient`'s 32-byte X25519 public key, as
/// libsodium's `crypto_box_seal` does.
pub fn seal_anonymous(recipient: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    PublicKey::from(*recipient)
        .seal(&mut rand::rngs::OsRng, plaintext)
        .map_err(|_| CryptoError::Malformed)
}

/// The private half of a key pair that [`seal_anonymous`] seals to. The
/// platforms Magentos pushes to hold theirs; this one serves tests and any
/// place that must open what it sealed.
pub struct AnonymousKey(SecretKey);

impl AnonymousKey {
    /// A fresh key pair.
    pub fn generate() -> Self {
        Self(SecretKey::generate(&mut rand::rngs::OsRng))
    }

    /// The public key to seal to.
    pub fn public(&self) -> [u8; 32] {
        *self.0.public_key().as_bytes()
    }

    /// Opens a message sealed to this key's public key.
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.0.unseal(sealed).map_err(|_| CryptoError::Open)
    }
}

impl std::fmt::Debug for AnonymousKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AnonymousKey(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recipient_opens_it_and_only_the_recipient() {
        let recipient = SecretKey::generate(&mut rand::rngs::OsRng);
        let other = SecretKey::generate(&mut rand::rngs::OsRng);
        let sealed =
            seal_anonymous(recipient.public_key().as_bytes(), b"postgres://secret").unwrap();

        assert_eq!(recipient.unseal(&sealed).unwrap(), b"postgres://secret");
        assert!(other.unseal(&sealed).is_err());
        // A sealed box is the ephemeral key (32), a tag (16), and the message.
        assert_eq!(sealed.len(), 32 + 16 + b"postgres://secret".len());
    }

    #[test]
    fn every_seal_differs() {
        let recipient = SecretKey::generate(&mut rand::rngs::OsRng);
        let one = seal_anonymous(recipient.public_key().as_bytes(), b"x").unwrap();
        let two = seal_anonymous(recipient.public_key().as_bytes(), b"x").unwrap();
        assert_ne!(one, two);
    }
}
