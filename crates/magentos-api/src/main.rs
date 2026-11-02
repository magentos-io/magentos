use std::{env, net::SocketAddr};

use magentos_api::serve;
use magentos_storage::SecretCipher;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "magentos_api=debug,tower_http=info".into()),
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

    serve(&database_url, bind_address, secret_cipher)
        .await
        .expect("Magentos API must run");
}
