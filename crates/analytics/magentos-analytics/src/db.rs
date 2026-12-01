//! Transactions on the analytics database.
//!
//! Every writing transaction opens here, so the change log attributes each
//! row a state table changes to the operation and the caller that asked.

use sqlx::{PgPool, Postgres, Transaction};

use crate::auth::Scope;

/// The role queries run as: it reads the query views only, under row-level
/// security (migrations/analytics/0003_query_access.sql).
const READER_ROLE: &str = "magentos_analytics_reader";

/// Longest a query may run before it is cancelled.
pub const QUERY_TIMEOUT: &str = "5s";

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

/// Opens a read-only transaction for a query by a caller limited to `scope`:
/// it runs as the reader role, sees only `scope`'s facts, and is cancelled
/// past [`QUERY_TIMEOUT`].
pub async fn begin_read(
    pool: &PgPool,
    scope: Scope,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place the analytics service opens a read transaction"
    )]
    let mut transaction = pool.begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *transaction)
        .await?;
    sqlx::query(&format!("SET LOCAL ROLE {READER_ROLE}"))
        .execute(&mut *transaction)
        .await?;
    let (all, project) = match scope {
        Scope::Deployment => ("deployment", String::new()),
        Scope::Project(project) => ("project", project.0.to_string()),
    };
    sqlx::query(
        "SELECT set_config('statement_timeout', $1, TRUE),
                set_config('magentos.scope', $2, TRUE),
                set_config('magentos.project_id', $3, TRUE)",
    )
    .bind(QUERY_TIMEOUT)
    .bind(all)
    .bind(project)
    .execute(&mut *transaction)
    .await?;
    Ok(transaction)
}
