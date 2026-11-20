//! Transactions on the identity database.
//!
//! Like the control plane's storage, every writing transaction opens here, so
//! it is tagged with the operation that caused it. The tag is what the
//! identity service's change log will attribute rows to.

use sqlx::{PgPool, Postgres, Transaction};

/// Opens a writing transaction tagged with `operation`, such as
/// `signing_keys.rotate`.
pub async fn begin_change(
    pool: &PgPool,
    operation: &str,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place the identity service opens a writing transaction"
    )]
    let mut transaction = pool.begin().await?;
    sqlx::query("SELECT set_config('magentos.operation', $1, TRUE)")
        .bind(operation)
        .execute(&mut *transaction)
        .await?;
    Ok(transaction)
}
