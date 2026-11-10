use std::{env, net::SocketAddr};

use magentos_api::{parse_allowed_origins, serve};
use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use magentos_worker::WorkerSettings;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "magentos_api=debug,magentos_worker=info,tower_http=info".into()
            }),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let database_url = env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let bind_address = env::var("MAGENTOS_BIND_ADDRESS")
        .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
        .parse::<SocketAddr>()
        .expect("MAGENTOS_BIND_ADDRESS must be a socket address");
    let secret_key = env::var("MAGENTOS_SECRET_KEY")
        .expect("MAGENTOS_SECRET_KEY must be a base64-encoded 32-byte root key");
    let secret_key_version =
        env::var("MAGENTOS_SECRET_KEY_VERSION").unwrap_or_else(|_| "v1".to_owned());
    let secret_cipher = SecretCipher::from_base64(&secret_key, secret_key_version)
        .expect("MAGENTOS_SECRET_KEY must be a base64-encoded 32-byte root key");

    let tracker_policy = BaseUrlPolicy {
        allow_private_hosts: env::var("MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS")
            .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true")),
    };
    if tracker_policy.allow_private_hosts {
        tracing::warn!(
            "MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS is set: tracker connections may target \
             http and private hosts; use it for local development only"
        );
    }

    let operator_token = env::var("MAGENTOS_OPERATOR_TOKEN").expect(
        "MAGENTOS_OPERATOR_TOKEN must be set: the bearer token that authorizes operator requests",
    );
    let operator_token = operator_token.trim();
    assert!(
        operator_token.len() >= magentos_api::MIN_OPERATOR_TOKEN_LENGTH,
        "MAGENTOS_OPERATOR_TOKEN must be at least {} characters; generate one with: openssl rand -base64 32",
        magentos_api::MIN_OPERATOR_TOKEN_LENGTH
    );

    // The outbox worker usually runs as its own `magentos-worker` process; this
    // runs it inside the API instead, with the same MAGENTOS_WORKER_* settings.
    let worker = env::var("MAGENTOS_EMBEDDED_WORKER")
        .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true"))
        .then(|| WorkerSettings::from_env().unwrap_or_else(|error| panic!("{error}")));

    // Origins of browser clients, such as a web console, that may call the API.
    let cors_origins =
        parse_allowed_origins(&env::var("MAGENTOS_CORS_ALLOWED_ORIGINS").unwrap_or_default())
            .unwrap_or_else(|error| panic!("MAGENTOS_CORS_ALLOWED_ORIGINS: {error}"));

    serve(
        &database_url,
        bind_address,
        secret_cipher,
        tracker_policy,
        operator_token,
        worker,
        cors_origins,
    )
    .await
    .expect("Magentos API must run");
}
