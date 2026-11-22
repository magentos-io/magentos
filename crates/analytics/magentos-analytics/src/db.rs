//! Transactions on the analytics database.
//!
//! Every writing transaction opens here, so the change log attributes each
//! row a state table changes to the operation and the caller that asked.

use sqlx::{PgPool, Postgres, Transaction};

/// Opens a writing transaction tagged with `operation`, such as
/// `events.apply`, and with the resource name of whoever acts, if any.
pub async fn begin_change(
    pool: &PgPool,
    operation: &str,
    actor: Option<&str>,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place the analytics service opens a writing transaction"
    )]
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "SELECT set_config('magentos.operation', $1, TRUE),
                set_config('magentos.actor', $2, TRUE)",
    )
    .bind(operation)
    .bind(actor.unwrap_or_default())
    .execute(&mut *transaction)
    .await?;
    Ok(transaction)
}
