//! Signing access tokens, which only the identity service does.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::pkcs8::EncodePrivateKey;
use jsonwebtoken::{
    Algorithm, EncodingKey, Header,
    jwk::{
        AlgorithmParameters, CommonParameters, EllipticCurve, Jwk, KeyAlgorithm,
        OctetKeyPairParameters, OctetKeyPairType, PublicKeyUse,
    },
};
use thiserror::Error;

/// Why a token could not be signed.
#[derive(Debug, Error)]
pub enum SignError {
    /// The private key could not be encoded for the JWT library.
    #[error("the signing key could not be encoded: {0}")]
    Key(String),
    /// The claims could not be encoded or signed.
    #[error("the token could not be signed: {0}")]
    Token(#[from] jsonwebtoken::errors::Error),
}

/// An Ed25519 key that signs access tokens, named by its key id (`kid`).
pub struct SigningKey {
    kid: String,
    key: ed25519_dalek::SigningKey,
    encoding: EncodingKey,
}

impl SigningKey {
    /// Generates a new key from the operating system's random source.
    pub fn generate(kid: impl Into<String>) -> Result<Self, SignError> {
        Self::from_key(
            kid.into(),
            ed25519_dalek::SigningKey::generate(&mut rand::rngs::OsRng),
        )
    }

    /// Restores a key from the 32-byte secret [`secret_bytes`](Self::secret_bytes) returned.
    pub fn from_secret_bytes(kid: impl Into<String>, secret: &[u8; 32]) -> Result<Self, SignError> {
        Self::from_key(kid.into(), ed25519_dalek::SigningKey::from_bytes(secret))
    }

    fn from_key(kid: String, key: ed25519_dalek::SigningKey) -> Result<Self, SignError> {
        let der = key
            .to_pkcs8_der()
            .map_err(|error| SignError::Key(error.to_string()))?;
        Ok(Self {
            kid,
            encoding: EncodingKey::from_ed_der(der.as_bytes()),
            key,
        })
    }

    /// The key id, sent as `kid` in every token it signs.
    pub fn kid(&self) -> &str {
        &self.kid
    }

    /// The 32-byte secret, for the caller to store encrypted.
    pub fn secret_bytes(&self) -> [u8; 32] {
        self.key.to_bytes()
    }

    /// The public key, as published in the JWKS.
    pub fn public_jwk(&self) -> Jwk {
        Jwk {
            common: CommonParameters {
                public_key_use: Some(PublicKeyUse::Signature),
                key_algorithm: Some(KeyAlgorithm::EdDSA),
                key_id: Some(self.kid.clone()),
                ..CommonParameters::default()
            },
            algorithm: AlgorithmParameters::OctetKeyPair(OctetKeyPairParameters {
                key_type: OctetKeyPairType::OctetKeyPair,
                curve: EllipticCurve::Ed25519,
                x: URL_SAFE_NO_PAD.encode(self.key.verifying_key().as_bytes()),
            }),
        }
    }

    /// Signs `claims`, usually [`crate::AccessClaims`], into a compact JWT.
    pub fn sign(&self, claims: &impl serde::Serialize) -> Result<String, SignError> {
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some(self.kid.clone());
        Ok(jsonwebtoken::encode(&header, claims, &self.encoding)?)
    }
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SigningKey")
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::SigningKey;

    #[test]
    fn a_key_restored_from_its_secret_publishes_the_same_public_key() {
        let key = SigningKey::generate("k1").unwrap();

        let restored = SigningKey::from_secret_bytes("k1", &key.secret_bytes()).unwrap();

        assert_eq!(restored.public_jwk(), key.public_jwk());
        assert_eq!(key.public_jwk().common.key_id.as_deref(), Some("k1"));
    }

    #[test]
    fn debug_output_never_shows_the_secret() {
        let key = SigningKey::generate("k1").unwrap();

        assert_eq!(format!("{key:?}"), r#"SigningKey { kid: "k1", .. }"#);
    }
}
