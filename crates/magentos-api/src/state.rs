//! Shared application state injected into route handlers.

use magentos_storage::{SecretCipher, Store};
use sqlx::PgPool;

/// Dependencies required by API handlers.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) store: Store,
}

impl AppState {
    /// Builds application state from the authoritative PostgreSQL pool.
    pub(crate) fn new(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self {
            store: Store::new(pool, secret_cipher),
        }
    }
}
