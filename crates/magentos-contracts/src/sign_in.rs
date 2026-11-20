//! Signing in at the identity service: the providers a person may sign in
//! through, and the OAuth token answer every grant shares.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Every session (refresh) token starts with this marker:
/// `mis_<8 base62 characters>_<32 base62 characters>`.
pub const SESSION_TOKEN_MARKER: &str = "mis_";
/// Grant of a one-time code the sign-in flow handed to the client (RFC 6749).
pub const AUTHORIZATION_CODE_GRANT: &str = "authorization_code";
/// Grant of a session token, for the next access token (RFC 6749).
pub const REFRESH_TOKEN_GRANT: &str = "refresh_token";
/// Grant a device polls with until its person signed in (RFC 8628).
pub const DEVICE_CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// The answer of `POST /identity/v1/device/authorize` (RFC 8628 section 3.2):
/// what a device shows its person, and what it polls with.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeviceSignInResponse {
    /// The secret the device polls `POST /identity/v1/token` with.
    pub device_code: String,
    /// What the person enters at `verification_uri`, such as `BDFH-JKLM`.
    pub user_code: String,
    /// The page where the person enters the code and signs in.
    pub verification_uri: String,
    /// The same page with the code filled in.
    pub verification_uri_complete: String,
    /// Seconds until the codes expire.
    pub expires_in: u64,
    /// Seconds the device waits between polls.
    pub interval: u64,
}

/// An identity provider a person may sign in through.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IdentityProviderSummary {
    /// Stable id, the `idp` of the access tokens of those it signs in.
    pub id: Uuid,
    /// The name in sign-in URLs: `/identity/v1/login/{slug}`.
    pub slug: String,
    /// The name to show.
    pub name: String,
}

/// The providers of `GET /identity/v1/providers`; empty when sign-in is off.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListIdentityProvidersResponse {
    /// The enabled providers.
    pub providers: Vec<IdentityProviderSummary>,
}

/// A successful answer of `POST /identity/v1/token` (RFC 6749 section 5.1).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TokenResponse {
    /// The access token, a JWT to send as `Authorization: Bearer`.
    pub access_token: String,
    /// The access token's type, for a token exchange (RFC 8693).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_token_type: Option<String>,
    /// Always `Bearer`.
    pub token_type: String,
    /// Seconds until the access token expires.
    pub expires_in: u64,
    /// The next session token, for a sign-in or a refresh: the one sent is
    /// spent, and presenting it again ends the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}
