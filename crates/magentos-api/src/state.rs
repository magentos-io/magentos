//! Shared application state injected into route handlers.

use magentos_domain::ConnectionProviderRegistry;
use magentos_storage::{SecretCipher, Store};
use sqlx::PgPool;

/// Dependencies required by API handlers.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) store: Store,
    pub(crate) connection_providers: ConnectionProviderRegistry,
}

impl AppState {
    /// Builds application state from the authoritative PostgreSQL pool.
    pub(crate) fn new(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self {
            store: Store::with_secret_cipher(pool, secret_cipher),
            connection_providers: ConnectionProviderRegistry::with_builtin(),
        }
    }
}
