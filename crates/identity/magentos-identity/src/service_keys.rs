//! Service keys: what background services exchange for access tokens of
//! kind `service`, limited to the key's scopes.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    IssueServiceKeyRequest, Mrn, SERVICE_KEY_MARKER, SERVICE_KEY_PREFIX_LENGTH,
    SERVICE_KEY_SECRET_LENGTH, ServiceKeyId, ServiceKeyResponse, ServiceScope, service_key_prefix,
};
use sqlx::{FromRow, PgPool};
use subtle::ConstantTimeEq;
use thiserror::Error;
use uuid::Uuid;

use crate::{
    agents::{hash_key, random_base62},
    db::{self, CommandError},
};

const ISSUE_SCOPE: &str = "service_keys.issue";
const REVOKE_SCOPE: &str = "service_keys.revoke";
const KEY_COLUMNS: &str = "id, name, scopes, prefix, created_at, expires_at, revoked_at";

/// Why a service key operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ServiceKeyError {
    /// No such key.
    #[error("service key not found")]
    KeyNotFound,
}

/// Issues a key, returned with its secret by the call that created it only.
pub async fn issue_key(
    pool: &PgPool,
    request: &IssueServiceKeyRequest,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<ServiceKeyResponse, CommandError<ServiceKeyError>> {
    let key_id = Uuid::new_v4();
    let prefix = random_base62(SERVICE_KEY_PREFIX_LENGTH);
    let key = format!(
        "{SERVICE_KEY_MARKER}{prefix}_{}",
        random_base62(SERVICE_KEY_SECRET_LENGTH)
    );
    let key_hash = hash_key(&key);
    let mut scopes: Vec<&str> = request.scopes.iter().map(|scope| scope.as_str()).collect();
    scopes.sort_unstable();
    scopes.dedup();
    let request_hash = hash_key(&format!(
        "{}:{scopes:?}:{:?}",
        request.name.trim(),
        request.expires_in_seconds
    ));
    let mut response = db::run_command(
        pool,
        ISSUE_SCOPE,
        actor,
        idempotency_key,
        &request_hash,
        201,
        async |transaction| {
            let row = sqlx::query_as::<_, KeyRow>(&format!(
                "INSERT INTO service_keys (id, name, scopes, prefix, key_hash, created_by, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6,
                         now() + make_interval(secs => $7::double precision))
                 RETURNING {KEY_COLUMNS}"
            ))
            .bind(key_id)
            .bind(request.name.trim())
            .bind(&scopes)
            .bind(&prefix)
            .bind(&key_hash)
            .bind(actor)
            .bind(request.expires_in_seconds.map(f64::from))
            .fetch_one(&mut **transaction)
            .await?;
            Ok(ServiceKeyResponse::from(row))
        },
    )
    .await?;
    // Only the call that inserted this key may reveal it.
    if response.id.0 == key_id {
        response.token = Some(key);
    }
    Ok(response)
}

/// Every service key, oldest first, without secrets.
pub async fn list_keys(pool: &PgPool) -> Result<Vec<ServiceKeyResponse>, sqlx::Error> {
    let rows = sqlx::query_as::<_, KeyRow>(&format!(
        "SELECT {KEY_COLUMNS} FROM service_keys ORDER BY created_at, id"
    ))
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(ServiceKeyResponse::from).collect())
}

/// Revokes a key. Revoking twice keeps the first time.
pub async fn revoke_key(
    pool: &PgPool,
    key_id: ServiceKeyId,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<ServiceKeyResponse, CommandError<ServiceKeyError>> {
    db::run_command(
        pool,
        REVOKE_SCOPE,
        actor,
        idempotency_key,
        &key_id.0.to_string(),
        200,
        async |transaction| {
            let row = sqlx::query_as::<_, KeyRow>(&format!(
                "UPDATE service_keys SET revoked_at = COALESCE(revoked_at, now())
                 WHERE id = $1 RETURNING {KEY_COLUMNS}"
            ))
            .bind(key_id.0)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(CommandError::Refused(ServiceKeyError::KeyNotFound))?;
            Ok(ServiceKeyResponse::from(row))
        },
    )
    .await
}

/// The id and scopes of a live key: neither revoked nor expired.
pub async fn authenticate(
    pool: &PgPool,
    key: &str,
) -> Result<Option<(Uuid, Vec<String>)>, sqlx::Error> {
    let Some(prefix) = service_key_prefix(key) else {
        return Ok(None);
    };
    let row = sqlx::query_as::<_, (String, Uuid, Vec<String>)>(
        "SELECT key_hash, id, scopes FROM service_keys
         WHERE prefix = $1 AND revoked_at IS NULL
           AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(prefix)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(stored, id, scopes)| {
        bool::from(hash_key(key).as_bytes().ct_eq(stored.as_bytes())).then_some((id, scopes))
    }))
}

#[derive(FromRow)]
struct KeyRow {
    id: Uuid,
    name: String,
    scopes: Vec<String>,
    prefix: String,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

impl From<KeyRow> for ServiceKeyResponse {
    fn from(row: KeyRow) -> Self {
        Self {
            id: ServiceKeyId(row.id),
            mrn: Mrn::new("service", row.id),
            name: row.name,
            scopes: row
                .scopes
                .iter()
                .filter_map(|scope| {
                    serde_json::from_value::<ServiceScope>(serde_json::Value::String(scope.clone()))
                        .ok()
                })
                .collect(),
            prefix: row.prefix,
            created_at: row.created_at,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
            token: None,
        }
    }
}
