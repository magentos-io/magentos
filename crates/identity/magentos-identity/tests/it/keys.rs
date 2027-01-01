//! Signing key rotation against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use jsonwebtoken::jwk::JwkSet;
use magentos_auth_token::{
    ACCESS_TOKEN_AUDIENCE, AccessClaims, AccessTokenVerifier, KeySource, TokenKind, VerifyError,
};
use magentos_identity::{
    keys::{KeyPolicy, KeyRing},
    secrets::SecretBox,
};
use sqlx::PgPool;
use uuid::Uuid;

const ISSUER: &str = "https://identity.example.com/";
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn policy() -> KeyPolicy {
    KeyPolicy::new(
        Duration::from_secs(30 * 24 * 60 * 60),
        Duration::from_secs(300),
    )
}

async fn ring(pool: &PgPool) -> KeyRing {
    let secrets = SecretBox::from_base64(ROOT_KEY, "v1".to_owned()).unwrap();
    KeyRing::load(pool.clone(), secrets, policy())
        .await
        .unwrap()
}

async fn kids(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT kid FROM signing_keys ORDER BY signs_from")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Moves every key's start back by `seconds`, as if that much time had passed.
async fn age_keys(pool: &PgPool, seconds: i64) {
    sqlx::query(
        "UPDATE signing_keys SET signs_from = signs_from - make_interval(secs => $1::double precision)",
    )
    .bind(seconds as f64)
    .execute(pool)
    .await
    .unwrap();
}

/// Serves the ring's JWKS to a verifier, as the HTTP route would.
struct Published(Arc<KeyRing>);

#[async_trait]
impl KeySource for Published {
    async fn fetch(&self) -> Result<JwkSet, VerifyError> {
        Ok(serde_json::from_value(self.0.jwks().await).unwrap())
    }
}

fn claims() -> AccessClaims {
    let now = chrono::Utc::now().timestamp();
    AccessClaims {
        iss: ISSUER.to_owned(),
        aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
        sub: AccessClaims::subject(TokenKind::Operator, None),
        iat: now,
        exp: now + 300,
        jti: Uuid::new_v4(),
        kind: TokenKind::Operator,
        sid: None,
        project: None,
        idp: None,
        recovery: false,
        instance_role: None,
        act: None,
        scopes: Vec::new(),
    }
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_first_load_creates_one_key_that_signs_and_is_published(pool: PgPool) {
    let ring = Arc::new(ring(&pool).await);
    ring.rotate().await.unwrap();

    assert_eq!(kids(&pool).await.len(), 1);
    let verifier = AccessTokenVerifier::with_key_source(ISSUER, Arc::new(Published(ring.clone())));
    let token = ring.signing_key().await.sign(&claims()).unwrap();
    assert_eq!(
        verifier.verify(&token).await.unwrap().kind,
        TokenKind::Operator
    );
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_secret_is_stored_only_sealed(pool: PgPool) {
    let ring = ring(&pool).await;
    let secret = ring.signing_key().await.secret_bytes();

    let stored: Vec<u8> = sqlx::query_scalar("SELECT secret_ciphertext FROM signing_keys")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert!(!stored.windows(secret.len()).any(|window| window == secret));
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_successor_is_published_before_it_signs_and_the_old_key_retires_after_the_grace(
    pool: PgPool,
) {
    let ring = ring(&pool).await;
    let first = ring.signing_key().await.kid().to_owned();

    // Ten minutes before the handover, the successor is created but waits.
    age_keys(&pool, 30 * 24 * 60 * 60 - 10 * 60).await;
    ring.rotate().await.unwrap();
    let both = kids(&pool).await;
    assert_eq!(both.len(), 2);
    assert_eq!(ring.signing_key().await.kid(), first);
    assert_eq!(ring.jwks().await["keys"].as_array().unwrap().len(), 2);

    // Past the handover the successor signs; the first stays for its tokens.
    age_keys(&pool, 11 * 60).await;
    ring.rotate().await.unwrap();
    assert_eq!(ring.signing_key().await.kid(), both[1]);
    assert_eq!(kids(&pool).await.len(), 2);

    // Past the grace, the first key is gone.
    age_keys(&pool, 300 + 90 + 1).await;
    ring.rotate().await.unwrap();
    assert_eq!(kids(&pool).await, [both[1].clone()]);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn replicas_rotating_together_create_one_key(pool: PgPool) {
    let first = ring(&pool).await;
    let second = ring(&pool).await;
    age_keys(&pool, 30 * 24 * 60 * 60).await;

    let (a, b) = tokio::join!(first.rotate(), second.rotate());
    a.unwrap();
    b.unwrap();

    assert_eq!(kids(&pool).await.len(), 2);
}
