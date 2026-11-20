//! Access tokens: what `magentos-identity` issues, and what every other
//! service checks before it trusts a caller.
//!
//! A caller holds a long-lived credential (an SSO session, an agent key, the
//! bootstrap operator token) and exchanges it at the identity service for a
//! short-lived access token: a JWT signed with Ed25519 (`EdDSA`) whose claims
//! are [`AccessClaims`]. Services verify it locally with an
//! [`AccessTokenVerifier`], against the public keys the identity service
//! publishes at [`JWKS_PATH`], so no request waits on the identity service.
//! Revoking a credential takes effect when its access tokens expire.
//!
//! Only the identity service holds a [`SigningKey`].

mod claims;
mod sign;
mod verify;

pub use claims::{AccessClaims, TokenKind};
pub use sign::{SignError, SigningKey};
pub use verify::{AccessTokenVerifier, HttpKeySource, KeySource, VerifyError};

/// Audience of every access token: the Magentos services.
pub const ACCESS_TOKEN_AUDIENCE: &str = "io.magentos";
/// Path, under the issuer URL, of the public keys that verify access tokens.
pub const JWKS_PATH: &str = ".well-known/jwks.json";
