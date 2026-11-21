//! Transactions on the identity database.
//!
//! Like the control plane's storage, every writing transaction opens here, so
//! the change log attributes each row it changes to the operation and to the
//! holder of the access token that asked for it.

use serde::{Serialize, de::DeserializeOwned};
use sqlx::{PgPool, Postgres, Transaction, types::Json};
use thiserror::Error;

/// How long a mutation's response is replayed for its `Idempotency-Key`.
const IDEMPOTENCY_TTL_HOURS: i32 = 24;

/// Why a stored command failed.
#[derive(Debug, Error)]
pub enum CommandError<E> {
    /// The database failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    /// The key was used before for a different request.
    #[error("the Idempotency-Key was already used for a different request")]
    KeyReused,
    /// The command itself refused.
    #[error(transparent)]
    Refused(E),
}

/// Opens a writing transaction tagged with `operation`, such as
/// `signing_keys.rotate`, and with the resource name of whoever acts, if any.
pub async fn begin_change(
    pool: &PgPool,
    operation: &str,
    actor: Option<&str>,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place the identity service opens a writing transaction"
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

/// Runs a mutation once per `(scope, key)`: a repeat with the same request
/// gets the stored response, one with a different request is refused.
///
/// `execute` runs in the command's transaction. The stored response is what
/// it returns; anything that must be shown only once, such as a new secret,
/// is added by the caller after this returns.
pub async fn run_command<T, E, F>(
    pool: &PgPool,
    scope: &'static str,
    actor: Option<&str>,
    key: &str,
    request_hash: &str,
    response_status: i16,
    execute: F,
) -> Result<T, CommandError<E>>
where
    T: Serialize + DeserializeOwned,
    F: AsyncFnOnce(&mut Transaction<'_, Postgres>) -> Result<T, CommandError<E>>,
{
    let mut transaction = begin_change(pool, scope, actor).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{scope}:{key}"))
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "DELETE FROM idempotency_keys WHERE scope = $1 AND key = $2 AND expires_at <= now()",
    )
    .bind(scope)
    .bind(key)
    .execute(&mut *transaction)
    .await?;
    let stored = sqlx::query_as::<_, (String, Json<serde_json::Value>)>(
        "SELECT request_hash, response_body FROM idempotency_keys WHERE scope = $1 AND key = $2",
    )
    .bind(scope)
    .bind(key)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((stored_hash, Json(body))) = stored {
        if stored_hash != request_hash {
            return Err(CommandError::KeyReused);
        }
        transaction.commit().await?;
        return serde_json::from_value(body)
            .map_err(|error| CommandError::Database(sqlx::Error::Decode(Box::new(error))));
    }

    let response = execute(&mut transaction).await?;
    sqlx::query(
        "INSERT INTO idempotency_keys
            (scope, key, request_hash, response_status, response_body, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6))",
    )
    .bind(scope)
    .bind(key)
    .bind(request_hash)
    .bind(response_status)
    .bind(Json(&response))
    .bind(IDEMPOTENCY_TTL_HOURS)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(response)
}
