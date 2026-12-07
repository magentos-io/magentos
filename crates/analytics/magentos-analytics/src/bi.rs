//! Direct SQL access for BI tools: which PostgreSQL roles read which
//! projects through the `bi` schema (docs/ANALYTICS.md, "BI access").
//!
//! A grant makes the role a member of `magentos_analytics_bi`, which may read
//! the views, and records the project in `bi_grants`, which row-level
//! security reads. Revoking a role's last grant takes the membership back.

use sqlx::PgPool;
use thiserror::Error;
use uuid::Uuid;

use crate::db;

/// The role BI logins become members of.
pub const BI_ROLE: &str = "magentos_analytics_bi";

/// Why a grant or a revocation failed.
#[derive(Debug, Error)]
pub enum BiError {
    /// No PostgreSQL role has that name.
    #[error("no PostgreSQL role is named {0}")]
    UnknownRole(String),
    /// The role is the service's own, a superuser, or one that bypasses
    /// row-level security: a grant would not limit it.
    #[error("{0} is not limited by row-level security; grant a role of its own")]
    Unlimited(String),
    /// The database failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// One grant.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Grant {
    /// The role.
    pub role_name: String,
    /// The project it reads; none for every project.
    pub project_id: Option<Uuid>,
}

/// Lets `role` read `project`, or every project; granting again does
/// nothing.
pub async fn grant(
    pool: &PgPool,
    role: &str,
    project: Option<Uuid>,
    actor: Option<&str>,
) -> Result<(), BiError> {
    let quoted = limited(pool, role).await?;
    let mut transaction = db::begin_change(pool, "bi.grant", actor).await?;
    sqlx::query(
        "INSERT INTO bi_grants (role_name, project_id, granted_by) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(role)
    .bind(project)
    .bind(actor)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(&format!("GRANT {BI_ROLE} TO {quoted}"))
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}

/// Takes back `role`'s grant of `project`, or every grant without one.
/// Returns how many grants went.
pub async fn revoke(
    pool: &PgPool,
    role: &str,
    project: Option<Uuid>,
    actor: Option<&str>,
) -> Result<u64, BiError> {
    let mut transaction = db::begin_change(pool, "bi.revoke", actor).await?;
    let revoked = sqlx::query(
        "DELETE FROM bi_grants WHERE role_name = $1 AND ($2::uuid IS NULL OR project_id = $2)",
    )
    .bind(role)
    .bind(project)
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    let left: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM bi_grants WHERE role_name = $1)")
            .bind(role)
            .fetch_one(&mut *transaction)
            .await?;
    let quoted: Option<String> =
        sqlx::query_scalar("SELECT quote_ident(rolname::text) FROM pg_roles WHERE rolname = $1")
            .bind(role)
            .fetch_optional(&mut *transaction)
            .await?;
    if let (false, Some(quoted)) = (left, quoted) {
        sqlx::query(&format!("REVOKE {BI_ROLE} FROM {quoted}"))
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    Ok(revoked)
}

/// Every grant, by role.
pub async fn list(pool: &PgPool) -> Result<Vec<Grant>, sqlx::Error> {
    sqlx::query_as("SELECT role_name, project_id FROM bi_grants ORDER BY role_name, project_id")
        .fetch_all(pool)
        .await
}

/// `role`, quoted, when row-level security limits it.
async fn limited(pool: &PgPool, role: &str) -> Result<String, BiError> {
    let found: Option<(String, bool)> = sqlx::query_as(
        "SELECT quote_ident(rolname::text), rolsuper OR rolbypassrls OR rolname = current_user
                OR rolname = 'magentos_analytics_reader'
         FROM pg_roles WHERE rolname = $1",
    )
    .bind(role)
    .fetch_optional(pool)
    .await?;
    match found {
        None => Err(BiError::UnknownRole(role.to_owned())),
        Some((_, true)) => Err(BiError::Unlimited(role.to_owned())),
        Some((quoted, false)) => Ok(quoted),
    }
}
