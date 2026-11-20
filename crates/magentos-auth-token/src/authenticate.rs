//! Turning whatever bearer a caller sends into verified claims.
//!
//! An access token is verified locally. Anything else, an agent key or the
//! operator token, is exchanged at the identity service for an access token,
//! which is then verified the same way. The result is cached under a hash of
//! the credential until that access token expires, so a service calls the
//! identity service about once per credential per token lifetime, and a
//! revoked credential stops working at the latest when its cached token
//! expires. The service never stores or checks a credential itself.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::Mutex;
use url::Url;

use crate::{AccessClaims, AccessTokenVerifier, HttpKeySource, JWKS_PATH, VerifyError};

/// Path of the identity service's routes under its base URL.
pub const IDENTITY_PATH: &str = "identity";
/// Path of the token endpoint under [`IDENTITY_PATH`].
pub const TOKEN_PATH: &str = "v1/token";
/// RFC 8693's grant type.
pub const TOKEN_EXCHANGE_GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
/// The token type of access tokens, and of the credentials exchanged for them.
pub const ACCESS_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";

/// Margin before an access token's expiry at which a cached one is dropped.
const EXPIRY_MARGIN: Duration = Duration::from_secs(30);
/// Most credentials cached at once; beyond it the cache starts afresh.
const MAX_CACHED: usize = 10_000;
/// How long an exchange may take.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a bearer was not accepted.
#[derive(Debug, Error)]
pub enum AuthenticateError {
    /// The bearer is not valid: answer 401.
    #[error("{0}")]
    Invalid(String),
    /// The identity service could not be asked, or its keys fetched: answer
    /// 503, the caller may retry.
    #[error("the identity service is unavailable: {0}")]
    Unavailable(String),
}

impl From<VerifyError> for AuthenticateError {
    fn from(error: VerifyError) -> Self {
        match error {
            VerifyError::KeysUnavailable(reason) => Self::Unavailable(reason),
            error => Self::Invalid(error.to_string()),
        }
    }
}

/// Why an exchange gave no access token.
#[derive(Debug, Error)]
pub enum ExchangeError {
    /// The identity service refused the credential.
    #[error("the credential is not valid")]
    Refused,
    /// The identity service could not be asked.
    #[error("{0}")]
    Unavailable(String),
}

/// What an exchange returned.
#[derive(Clone, Debug, Deserialize)]
pub struct ExchangedToken {
    /// The access token.
    pub access_token: String,
    /// Seconds until it expires.
    pub expires_in: u64,
}

/// Exchanges a credential for an access token.
#[async_trait]
pub trait CredentialExchange: Send + Sync {
    /// Asks for an access token for `credential`.
    async fn exchange(&self, credential: &str) -> Result<ExchangedToken, ExchangeError>;
}

/// Exchanges at an identity service's token endpoint over HTTP.
pub struct HttpExchange {
    url: Url,
    http: reqwest::Client,
}

impl HttpExchange {
    /// Exchanges at `url`, the token endpoint.
    pub fn new(url: Url) -> Self {
        Self {
            url,
            http: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl CredentialExchange for HttpExchange {
    async fn exchange(&self, credential: &str) -> Result<ExchangedToken, ExchangeError> {
        let unavailable = |error: reqwest::Error| ExchangeError::Unavailable(error.to_string());
        let response = self
            .http
            .post(self.url.clone())
            .timeout(EXCHANGE_TIMEOUT)
            .form(&[
                ("grant_type", TOKEN_EXCHANGE_GRANT),
                ("subject_token", credential),
                ("subject_token_type", ACCESS_TOKEN_TYPE),
            ])
            .send()
            .await
            .map_err(unavailable)?;
        // RFC 6749: a refused credential is a 400 (or 401 for a client).
        if matches!(response.status().as_u16(), 400 | 401) {
            return Err(ExchangeError::Refused);
        }
        response
            .error_for_status()
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)
    }
}

struct Cached {
    claims: AccessClaims,
    until: Instant,
}

/// Verifies access tokens and exchanges other credentials, for one identity
/// service.
pub struct Authenticator {
    verifier: Arc<AccessTokenVerifier>,
    exchange: Arc<dyn CredentialExchange>,
    cache: Mutex<HashMap<[u8; 32], Cached>>,
}

impl Authenticator {
    /// Trusts the identity service reachable at `base_url` (such as
    /// `http://identity:8085`), whose tokens carry `issuer` as `iss`.
    pub fn for_identity(base_url: &Url, issuer: &str) -> Result<Self, url::ParseError> {
        let mut base = base_url.clone();
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        let identity = base.join(&format!("{IDENTITY_PATH}/"))?;
        let keys = Arc::new(HttpKeySource::new(identity.join(JWKS_PATH)?));
        Ok(Self::new(
            Arc::new(AccessTokenVerifier::with_key_source(issuer, keys)),
            Arc::new(HttpExchange::new(identity.join(TOKEN_PATH)?)),
        ))
    }

    /// Verifies with `verifier` and exchanges through `exchange`.
    pub fn new(verifier: Arc<AccessTokenVerifier>, exchange: Arc<dyn CredentialExchange>) -> Self {
        Self {
            verifier,
            exchange,
            cache: Mutex::default(),
        }
    }

    /// The claims `bearer` stands for.
    pub async fn authenticate(&self, bearer: &str) -> Result<AccessClaims, AuthenticateError> {
        if is_access_token(bearer) {
            return Ok(self.verifier.verify(bearer).await?);
        }
        let key: [u8; 32] = Sha256::digest(bearer.as_bytes()).into();
        let now = Instant::now();
        if let Some(cached) = self.cache.lock().await.get(&key)
            && cached.until > now
        {
            return Ok(cached.claims.clone());
        }

        let exchanged = self
            .exchange
            .exchange(bearer)
            .await
            .map_err(|error| match error {
                ExchangeError::Refused => {
                    AuthenticateError::Invalid("the bearer token is not valid".to_owned())
                }
                ExchangeError::Unavailable(reason) => AuthenticateError::Unavailable(reason),
            })?;
        let claims = self.verifier.verify(&exchanged.access_token).await?;
        let lifetime = Duration::from_secs(exchanged.expires_in).saturating_sub(EXPIRY_MARGIN);

        let mut cache = self.cache.lock().await;
        if cache.len() >= MAX_CACHED {
            cache.retain(|_, cached| cached.until > now);
            if cache.len() >= MAX_CACHED {
                cache.clear();
            }
        }
        cache.insert(
            key,
            Cached {
                claims: claims.clone(),
                until: now + lifetime,
            },
        );
        Ok(claims)
    }
}

/// Whether `bearer` is shaped like a JWT, rather than an opaque credential.
pub fn is_access_token(bearer: &str) -> bool {
    bearer.starts_with("eyJ") && bearer.split('.').count() == 3
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use async_trait::async_trait;

    use super::{
        AuthenticateError, Authenticator, CredentialExchange, ExchangeError, ExchangedToken,
        is_access_token,
    };
    use crate::{TokenKind, testing::TestIssuer};

    /// Counts the exchanges it forwards to a test issuer.
    struct Counting(Arc<TestIssuer>, AtomicUsize);

    #[async_trait]
    impl CredentialExchange for Counting {
        async fn exchange(&self, credential: &str) -> Result<ExchangedToken, ExchangeError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.0.exchange(credential).await
        }
    }

    #[tokio::test]
    async fn an_access_token_is_verified_without_an_exchange() {
        let issuer = TestIssuer::new();
        let counting = Arc::new(Counting(issuer.clone(), AtomicUsize::new(0)));
        let authenticator = Authenticator::new(issuer.verifier(), counting.clone());

        let claims = authenticator
            .authenticate(&issuer.operator_token())
            .await
            .unwrap();

        assert_eq!(claims.kind, TokenKind::Operator);
        assert_eq!(counting.1.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_credential_is_exchanged_once_while_its_token_lasts() {
        let issuer = TestIssuer::new();
        issuer.accept_operator_credential("operator-credential");
        let counting = Arc::new(Counting(issuer.clone(), AtomicUsize::new(0)));
        let authenticator = Authenticator::new(issuer.verifier(), counting.clone());

        for _ in 0..3 {
            let claims = authenticator
                .authenticate("operator-credential")
                .await
                .unwrap();
            assert_eq!(claims.kind, TokenKind::Operator);
        }
        assert_eq!(counting.1.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_refused_credential_is_invalid_and_not_cached() {
        let issuer = TestIssuer::new();
        let counting = Arc::new(Counting(issuer.clone(), AtomicUsize::new(0)));
        let authenticator = Authenticator::new(issuer.verifier(), counting.clone());

        for _ in 0..2 {
            assert!(matches!(
                authenticator.authenticate("mag_unknown").await,
                Err(AuthenticateError::Invalid(_))
            ));
        }
        assert_eq!(counting.1.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn only_a_jwt_shape_counts_as_an_access_token() {
        assert!(is_access_token("eyJhbGciOiJFZERTQSJ9.eyJ9.c2ln"));
        assert!(!is_access_token("mag_Abcdefgh_secret"));
        assert!(!is_access_token("eyJ-but-one-part"));
    }
}
