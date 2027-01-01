//! Verifying access tokens against the identity service's public keys.
//!
//! The keys are fetched once and cached. A token signed with a key the cache
//! does not hold triggers a fetch, at most once per [`MIN_REFRESH_INTERVAL`],
//! so a rotated key is picked up at once and a flood of forged key ids cannot
//! flood the identity service. The cache is also refreshed when older than
//! [`MAX_KEY_AGE`], so a key the identity service withdrew stops verifying.
//! If a refresh fails, the cached keys go on verifying.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, jwk::JwkSet};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};
use url::Url;

use crate::{ACCESS_TOKEN_AUDIENCE, AccessClaims, JWKS_PATH};

/// Shortest pause between two fetches of the keys.
const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(10);
/// Age after which the keys are fetched again.
const MAX_KEY_AGE: Duration = Duration::from_secs(5 * 60);
/// Clock difference tolerated on `exp`.
const LEEWAY_SECONDS: u64 = 30;
/// How long a fetch of the keys may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a token was not accepted.
#[derive(Debug, Error)]
pub enum VerifyError {
    /// The token is not a JWT, or not one the identity service issues.
    #[error("the token is not an access token")]
    Malformed,
    /// No published key has the token's key id.
    #[error("the token was signed with an unknown key")]
    UnknownKey,
    /// The token expired.
    #[error("the access token expired")]
    Expired,
    /// The signature, issuer, audience, or another claim is wrong.
    #[error("the access token is not valid: {0}")]
    Invalid(String),
    /// The keys could not be fetched and none are cached.
    #[error("the identity service's keys are unavailable: {0}")]
    KeysUnavailable(String),
}

/// Where the public keys come from.
#[async_trait]
pub trait KeySource: Send + Sync {
    /// Fetches the current key set.
    async fn fetch(&self) -> Result<JwkSet, VerifyError>;
}

/// Keys fetched over HTTP from the identity service.
pub struct HttpKeySource {
    url: Url,
    http: reqwest::Client,
}

impl HttpKeySource {
    /// Keys published at `url`.
    pub fn new(url: Url) -> Self {
        Self {
            url,
            http: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl KeySource for HttpKeySource {
    async fn fetch(&self) -> Result<JwkSet, VerifyError> {
        let unavailable = |error: reqwest::Error| VerifyError::KeysUnavailable(error.to_string());
        self.http
            .get(self.url.clone())
            .timeout(FETCH_TIMEOUT)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)
    }
}

#[derive(Default)]
struct KeyCache {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
}

/// Checks access tokens issued by one identity service.
pub struct AccessTokenVerifier {
    validation: Validation,
    source: Arc<dyn KeySource>,
    cache: RwLock<KeyCache>,
    refreshing: Mutex<()>,
}

impl AccessTokenVerifier {
    /// Trusts tokens of the identity service at `issuer`, its public URL,
    /// fetching the keys from [`JWKS_PATH`] under it.
    pub fn for_issuer(issuer: &Url) -> Result<Self, url::ParseError> {
        let mut base = issuer.clone();
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        let keys = base.join(JWKS_PATH)?;
        Ok(Self::with_key_source(
            issuer.as_str(),
            Arc::new(HttpKeySource::new(keys)),
        ))
    }

    /// Trusts tokens issued by `issuer`, with keys from `source`.
    pub fn with_key_source(issuer: &str, source: Arc<dyn KeySource>) -> Self {
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_issuer(&[issuer]);
        validation.set_audience(&[ACCESS_TOKEN_AUDIENCE]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        validation.leeway = LEEWAY_SECONDS;
        Self {
            validation,
            source,
            cache: RwLock::default(),
            refreshing: Mutex::default(),
        }
    }

    /// Returns the claims of `token` once its signature and claims check out.
    pub async fn verify(&self, token: &str) -> Result<AccessClaims, VerifyError> {
        let header = jsonwebtoken::decode_header(token).map_err(|_| VerifyError::Malformed)?;
        if header.alg != Algorithm::EdDSA {
            return Err(VerifyError::Malformed);
        }
        let kid = header.kid.ok_or(VerifyError::Malformed)?;

        self.refresh_if_stale().await?;
        let key = match self.key(&kid).await {
            Some(key) => key,
            None => {
                self.refresh(false).await?;
                self.key(&kid).await.ok_or(VerifyError::UnknownKey)?
            }
        };

        jsonwebtoken::decode::<AccessClaims>(token, &key, &self.validation)
            .map(|data| data.claims)
            .map_err(|error| match error.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature => VerifyError::Expired,
                _ => VerifyError::Invalid(error.to_string()),
            })
    }

    async fn key(&self, kid: &str) -> Option<DecodingKey> {
        self.cache.read().await.keys.get(kid).cloned()
    }

    async fn refresh_if_stale(&self) -> Result<(), VerifyError> {
        let stale = self
            .cache
            .read()
            .await
            .fetched_at
            .is_none_or(|fetched_at| fetched_at.elapsed() >= MAX_KEY_AGE);
        if stale {
            self.refresh(true).await
        } else {
            Ok(())
        }
    }

    /// Fetches the keys, unless another caller just did. A failure keeps the
    /// cached keys, and fails only when there are none.
    async fn refresh(&self, only_if_stale: bool) -> Result<(), VerifyError> {
        let _refreshing = self.refreshing.lock().await;
        let fetched_at = self.cache.read().await.fetched_at;
        let due = match fetched_at {
            None => true,
            Some(fetched_at) if only_if_stale => fetched_at.elapsed() >= MAX_KEY_AGE,
            Some(fetched_at) => fetched_at.elapsed() >= MIN_REFRESH_INTERVAL,
        };
        if !due {
            return Ok(());
        }

        match self.source.fetch().await {
            Ok(set) => {
                let keys = set
                    .keys
                    .iter()
                    .filter_map(|jwk| {
                        let kid = jwk.common.key_id.clone()?;
                        DecodingKey::from_jwk(jwk).ok().map(|key| (kid, key))
                    })
                    .collect();
                *self.cache.write().await = KeyCache {
                    keys,
                    fetched_at: Some(Instant::now()),
                };
                Ok(())
            }
            Err(error) => {
                let mut cache = self.cache.write().await;
                if cache.keys.is_empty() {
                    return Err(error);
                }
                tracing::warn!(%error, "refreshing the identity keys failed; keeping the cached ones");
                // Wait a full interval before trying again.
                cache.fetched_at = Some(Instant::now());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use async_trait::async_trait;
    use jsonwebtoken::jwk::JwkSet;
    use uuid::Uuid;

    use super::{AccessTokenVerifier, KeySource, VerifyError};
    use crate::{ACCESS_TOKEN_AUDIENCE, AccessClaims, SigningKey, TokenKind};

    const ISSUER: &str = "https://identity.example.com/";

    /// Serves whatever keys the test puts in, counting fetches.
    #[derive(Default)]
    struct Keys {
        set: Mutex<Vec<jsonwebtoken::jwk::Jwk>>,
        fetches: AtomicUsize,
        down: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl KeySource for Keys {
        async fn fetch(&self) -> Result<JwkSet, VerifyError> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            if self.down.load(Ordering::SeqCst) {
                return Err(VerifyError::KeysUnavailable("down".to_owned()));
            }
            Ok(JwkSet {
                keys: self.set.lock().unwrap().clone(),
            })
        }
    }

    fn claims(issuer: &str, expires_in: i64) -> AccessClaims {
        let now = chrono::Utc::now().timestamp();
        let agent = Uuid::new_v4();
        AccessClaims {
            iss: issuer.to_owned(),
            aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
            sub: AccessClaims::subject(TokenKind::Agent, Some(agent)),
            iat: now,
            exp: now + expires_in,
            jti: Uuid::new_v4(),
            kind: TokenKind::Agent,
            sid: None,
            project: None,
            idp: None,
            recovery: false,
            instance_role: None,
            act: None,
            scopes: Vec::new(),
        }
    }

    fn setup(keys: &[&SigningKey]) -> (Arc<Keys>, AccessTokenVerifier) {
        let source = Arc::new(Keys::default());
        *source.set.lock().unwrap() = keys.iter().map(|key| key.public_jwk()).collect();
        let verifier = AccessTokenVerifier::with_key_source(ISSUER, source.clone());
        (source, verifier)
    }

    #[tokio::test]
    async fn a_token_signed_by_a_published_key_is_accepted() {
        let key = SigningKey::generate("k1").unwrap();
        let (_, verifier) = setup(&[&key]);
        let issued = claims(ISSUER, 300);

        let verified = verifier.verify(&key.sign(&issued).unwrap()).await.unwrap();

        assert_eq!(verified, issued);
    }

    #[tokio::test]
    async fn wrong_issuer_audience_expiry_or_signature_is_refused() {
        let key = SigningKey::generate("k1").unwrap();
        let (_, verifier) = setup(&[&key]);

        let other_issuer = key.sign(&claims("https://evil.example.com/", 300)).unwrap();
        assert!(matches!(
            verifier.verify(&other_issuer).await,
            Err(VerifyError::Invalid(_))
        ));

        let mut other_audience = claims(ISSUER, 300);
        other_audience.aud = "someone-else".to_owned();
        assert!(matches!(
            verifier.verify(&key.sign(&other_audience).unwrap()).await,
            Err(VerifyError::Invalid(_))
        ));

        let expired = key.sign(&claims(ISSUER, -120)).unwrap();
        assert!(matches!(
            verifier.verify(&expired).await,
            Err(VerifyError::Expired)
        ));

        // Same key id, different key: the signature does not match.
        let impostor = SigningKey::generate("k1").unwrap();
        assert!(matches!(
            verifier
                .verify(&impostor.sign(&claims(ISSUER, 300)).unwrap())
                .await,
            Err(VerifyError::Invalid(_))
        ));

        assert!(matches!(
            verifier.verify("not-a-jwt").await,
            Err(VerifyError::Malformed)
        ));
    }

    #[tokio::test]
    async fn a_rotated_key_is_fetched_once_and_unknown_keys_do_not_flood_the_source() {
        let old = SigningKey::generate("old").unwrap();
        let (source, verifier) = setup(&[&old]);
        verifier
            .verify(&old.sign(&claims(ISSUER, 300)).unwrap())
            .await
            .unwrap();
        assert_eq!(source.fetches.load(Ordering::SeqCst), 1);

        let forged = SigningKey::generate("forged").unwrap();
        for _ in 0..5 {
            assert!(matches!(
                verifier
                    .verify(&forged.sign(&claims(ISSUER, 300)).unwrap())
                    .await,
                Err(VerifyError::UnknownKey)
            ));
        }
        // The first fetch was just now, so unknown keys wait for the interval.
        assert_eq!(source.fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn without_any_key_a_failed_fetch_is_reported() {
        let key = SigningKey::generate("k1").unwrap();
        let (source, verifier) = setup(&[&key]);
        source.down.store(true, Ordering::SeqCst);

        assert!(matches!(
            verifier
                .verify(&key.sign(&claims(ISSUER, 300)).unwrap())
                .await,
            Err(VerifyError::KeysUnavailable(_))
        ));
    }

    #[tokio::test]
    async fn keys_are_fetched_from_the_issuers_well_known_path() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{method, path},
        };

        let key = SigningKey::generate("k1").unwrap();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/identity/.well-known/jwks.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"keys": [key.public_jwk()]})),
            )
            .mount(&server)
            .await;
        let issuer = url::Url::parse(&format!("{}/identity", server.uri())).unwrap();
        let verifier = AccessTokenVerifier::for_issuer(&issuer).unwrap();

        let verified = verifier
            .verify(&key.sign(&claims(issuer.as_str(), 300)).unwrap())
            .await
            .unwrap();

        assert_eq!(verified.kind, TokenKind::Agent);
    }
}
