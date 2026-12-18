//! A runner host's identity key (ADR 0015): Ed25519, made once on the machine,
//! its public half registered with the server and trusted by an operator.
//! The host signs what it asks the server to seal to, so a stolen agent token
//! used from another machine, which holds no trusted host key, receives no
//! secrets.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use crate::{CryptoError, DataKey};

/// The private half of a host's identity.
pub struct HostKey(SigningKey);

impl HostKey {
    /// A fresh key.
    pub fn generate() -> Self {
        Self(SigningKey::from_bytes(DataKey::generate().expose()))
    }

    /// A key from its 32 secret bytes, as stored on the host.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&bytes))
    }

    /// The 32 secret bytes, to store on the host and nowhere else.
    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// The public key to register.
    pub fn public(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    /// Signs `message`.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

impl std::fmt::Debug for HostKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("HostKey(<redacted>)")
    }
}

/// Checks that `signature` on `message` was made by the key behind `public`.
pub fn verify_host_signature(
    public: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), CryptoError> {
    VerifyingKey::from_bytes(public)
        .map_err(|_| CryptoError::Malformed)?
        .verify(message, &Signature::from_bytes(signature))
        .map_err(|_| CryptoError::Open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_verifies_only_for_its_key_and_message() {
        let (host, other) = (HostKey::generate(), HostKey::generate());
        let signature = host.sign(b"recipient");
        assert!(verify_host_signature(&host.public(), b"recipient", &signature).is_ok());
        assert!(verify_host_signature(&host.public(), b"another", &signature).is_err());
        assert!(verify_host_signature(&other.public(), b"recipient", &signature).is_err());
    }

    #[test]
    fn a_key_survives_storage() {
        let host = HostKey::generate();
        let restored = HostKey::from_bytes(host.to_bytes());
        assert_eq!(host.public(), restored.public());
    }
}
