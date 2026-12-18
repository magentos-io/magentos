//! Sealing to a public key (ADR 0015): the sender needs only the recipient's
//! public key, and only the holder of the private key can open the result.
//!
//! The sender makes an ephemeral X25519 key per message, derives a one-use
//! symmetric key from the shared secret and both public keys, and seals with
//! the same envelope as everything else. A stolen token alone opens nothing:
//! the private key never leaves the runner's memory.

use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Context, CryptoError, DataKey, Envelope, derive};

/// The private half of a recipient's key pair, kept in memory for as long as
/// the recipient expects messages (a runner: one attempt).
pub struct RecipientKey(StaticSecret);

impl RecipientKey {
    /// A fresh key pair.
    pub fn generate() -> Self {
        Self(StaticSecret::from(*DataKey::generate().expose()))
    }

    /// A key from its 32 secret bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(StaticSecret::from(bytes))
    }

    /// The public key to hand to senders.
    pub fn public(&self) -> [u8; 32] {
        PublicKey::from(&self.0).to_bytes()
    }
}

impl std::fmt::Debug for RecipientKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RecipientKey(<redacted>)")
    }
}

/// A message sealed to a recipient's public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedBox {
    /// The sender's one-use public key.
    pub ephemeral_public: [u8; 32],
    /// The sealed message.
    pub envelope: Envelope,
}

fn message_key(shared: &[u8; 32], ephemeral: &[u8; 32], recipient: &[u8; 32]) -> DataKey {
    let hex = |bytes: &[u8; 32]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    derive(
        &DataKey::from_bytes(*shared),
        &format!(
            "magentos sealed box v1 {} {}",
            hex(ephemeral),
            hex(recipient)
        ),
    )
}

/// Seals `plaintext` so that only the holder of the private key behind
/// `recipient` can open it, bound to `context`.
pub fn seal_to(recipient: &[u8; 32], context: &Context, plaintext: &[u8]) -> SealedBox {
    let ephemeral = StaticSecret::from(*DataKey::generate().expose());
    let ephemeral_public = PublicKey::from(&ephemeral).to_bytes();
    let shared = ephemeral.diffie_hellman(&PublicKey::from(*recipient));
    let key = message_key(shared.as_bytes(), &ephemeral_public, recipient);
    SealedBox {
        ephemeral_public,
        envelope: Envelope::seal(&key, context, plaintext),
    }
}

/// Opens a [`SealedBox`] made for `key`'s public key and the same `context`.
pub fn open_sealed(
    key: &RecipientKey,
    context: &Context,
    sealed: &SealedBox,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let shared = key
        .0
        .diffie_hellman(&PublicKey::from(sealed.ephemeral_public));
    let message = message_key(shared.as_bytes(), &sealed.ephemeral_public, &key.public());
    sealed.envelope.open(&message, context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_recipient_opens_it() {
        let (alice, mallory) = (RecipientKey::generate(), RecipientKey::generate());
        let context = Context::new("parcel").with("task-1");
        let sealed = seal_to(&alice.public(), &context, b"DATABASE_URL=postgres://x");

        assert_eq!(
            &*open_sealed(&alice, &context, &sealed).unwrap(),
            b"DATABASE_URL=postgres://x"
        );
        assert_eq!(
            open_sealed(&mallory, &context, &sealed),
            Err(CryptoError::Open)
        );
    }

    #[test]
    fn a_different_context_does_not_open_it() {
        let alice = RecipientKey::generate();
        let sealed = seal_to(
            &alice.public(),
            &Context::new("parcel").with("task-1"),
            b"x",
        );
        assert!(open_sealed(&alice, &Context::new("parcel").with("task-2"), &sealed).is_err());
    }

    #[test]
    fn every_message_uses_a_fresh_ephemeral_key() {
        let alice = RecipientKey::generate();
        let context = Context::new("parcel");
        let (one, two) = (
            seal_to(&alice.public(), &context, b"x"),
            seal_to(&alice.public(), &context, b"x"),
        );
        assert_ne!(one.ephemeral_public, two.ephemeral_public);
        assert_ne!(one.envelope, two.envelope);
    }

    #[test]
    fn a_swapped_ephemeral_key_does_not_open_it() {
        let alice = RecipientKey::generate();
        let context = Context::new("parcel");
        let mut sealed = seal_to(&alice.public(), &context, b"x");
        sealed.ephemeral_public = RecipientKey::generate().public();
        assert!(open_sealed(&alice, &context, &sealed).is_err());
    }
}
