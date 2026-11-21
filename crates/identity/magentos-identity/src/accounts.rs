//! People's accounts.
//!
//! The identity service owns them: an operator invites one by email, and its
//! first sign-in makes it active. Every change is queued in the outbox as an
//! `io.magentos.account.*` event, in the same transaction, so the control
//! plane's copy in `users` follows (see [`crate::publish`]).

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ACCOUNT_DISABLED_EVENT, ACCOUNT_PROVISIONED_EVENT, ACCOUNT_UPDATED_EVENT, AccountResponse,
    AccountStatus, CreateAccountRequest, InstanceRole, Mrn, UpdateAccountRequest, UserId,
    validate_create_account, validate_update_account,
};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Transaction, types::Json};
use thiserror::Error;
use uuid::Uuid;

use crate::db::{self, CommandError};

const CREATE_SCOPE: &str = "accounts.create";
const UPDATE_SCOPE: &str = "accounts.update";
const DISABLE_SCOPE: &str = "accounts.disable";
pub(crate) const ACCOUNT_COLUMNS: &str =
    "user_id, email, display_name, status, instance_role, created_at, activated_at, disabled_at";
const EMAIL_CONSTRAINT: &str = "accounts_email_key";
/// The aggregate the account events belong to.
const AGGREGATE_TYPE: &str = "account";

/// Why an account operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AccountError {
    /// The request is malformed.
    #[error(transparent)]
    Invalid(#[from] magentos_contracts::ValidationError),
    /// Another account has this email.
    #[error("another account already has this email")]
    EmailTaken,
    /// No such account.
    #[error("account not found")]
    NotFound,
}

/// Invites a person: a new account, `invited` until its first sign-in.
pub async fn create_account(
    pool: &PgPool,
    request: &CreateAccountRequest,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<AccountResponse, CommandError<AccountError>> {
    let email = validate_create_account(request).map_err(refused)?;
    let display_name = request.display_name.trim().to_owned();
    let request_hash = hash(&(CREATE_SCOPE, &email, &display_name));
    db::run_command(
        pool,
        CREATE_SCOPE,
        actor,
        idempotency_key,
        &request_hash,
        201,
        async |transaction| {
            let row = sqlx::query_as::<_, AccountRow>(&format!(
                "INSERT INTO accounts (user_id, email, display_name)
                 VALUES ($1, $2, $3) RETURNING {ACCOUNT_COLUMNS}"
            ))
            .bind(Uuid::new_v4())
            .bind(&email)
            .bind(&display_name)
            .fetch_one(&mut **transaction)
            .await
            .map_err(email_taken)?;
            let account = AccountResponse::try_from(row)?;
            enqueue(transaction, ACCOUNT_PROVISIONED_EVENT, &account).await?;
            Ok(account)
        },
    )
    .await
}

/// Changes an account's email or display name; an absent field is kept.
pub async fn update_account(
    pool: &PgPool,
    user_id: UserId,
    request: &UpdateAccountRequest,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<AccountResponse, CommandError<AccountError>> {
    let email = validate_update_account(request).map_err(refused)?;
    let display_name = request
        .display_name
        .as_deref()
        .map(|name| name.trim().to_owned());
    let request_hash = hash(&(UPDATE_SCOPE, user_id.0, &email, &display_name));
    db::run_command(
        pool,
        UPDATE_SCOPE,
        actor,
        idempotency_key,
        &request_hash,
        200,
        async |transaction| {
            let row = sqlx::query_as::<_, AccountRow>(&format!(
                "UPDATE accounts
                 SET email = COALESCE($2, email), display_name = COALESCE($3, display_name)
                 WHERE user_id = $1 AND deleted_at IS NULL
                 RETURNING {ACCOUNT_COLUMNS}"
            ))
            .bind(user_id.0)
            .bind(&email)
            .bind(&display_name)
            .fetch_optional(&mut **transaction)
            .await
            .map_err(email_taken)?
            .ok_or(CommandError::Refused(AccountError::NotFound))?;
            let account = AccountResponse::try_from(row)?;
            enqueue(transaction, ACCOUNT_UPDATED_EVENT, &account).await?;
            Ok(account)
        },
    )
    .await
}

/// Disables an account: it can no longer sign in, and its sessions end.
/// Disabling twice keeps the first time.
pub async fn disable_account(
    pool: &PgPool,
    user_id: UserId,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<AccountResponse, CommandError<AccountError>> {
    let request_hash = hash(&(DISABLE_SCOPE, user_id.0));
    db::run_command(
        pool,
        DISABLE_SCOPE,
        actor,
        idempotency_key,
        &request_hash,
        200,
        async |transaction| {
            let row = sqlx::query_as::<_, AccountRow>(&format!(
                "UPDATE accounts
                 SET status = 'disabled', disabled_at = COALESCE(disabled_at, now())
                 WHERE user_id = $1 AND deleted_at IS NULL
                 RETURNING {ACCOUNT_COLUMNS}"
            ))
            .bind(user_id.0)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(CommandError::Refused(AccountError::NotFound))?;
            let account = AccountResponse::try_from(row)?;
            crate::sessions::revoke_all(transaction, user_id.0).await?;
            enqueue(transaction, ACCOUNT_DISABLED_EVENT, &account).await?;
            Ok(account)
        },
    )
    .await
}

/// One account, unless it is unknown or deleted.
pub async fn get_account(
    pool: &PgPool,
    user_id: UserId,
) -> Result<Option<AccountResponse>, sqlx::Error> {
    sqlx::query_as::<_, AccountRow>(&format!(
        "SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE user_id = $1 AND deleted_at IS NULL"
    ))
    .bind(user_id.0)
    .fetch_optional(pool)
    .await?
    .map(AccountResponse::try_from)
    .transpose()
}

/// Every account that is not deleted, oldest first.
pub async fn list_accounts(pool: &PgPool) -> Result<Vec<AccountResponse>, sqlx::Error> {
    sqlx::query_as::<_, AccountRow>(&format!(
        "SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE deleted_at IS NULL
         ORDER BY created_at, user_id"
    ))
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(AccountResponse::try_from)
    .collect()
}

/// Marks an account deleted, because the control plane deleted its user.
/// The control plane already forgot it, so no event goes back.
pub async fn record_deletion(
    transaction: &mut Transaction<'static, Postgres>,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE accounts SET deleted_at = COALESCE(deleted_at, now()) WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// Adopts a user the control plane created before accounts moved here: an
/// invited account without an email, which an operator completes with
/// [`update_account`]. Returns whether it was new.
pub async fn adopt_user(
    transaction: &mut Transaction<'static, Postgres>,
    user_id: Uuid,
    name: &str,
    created_at: DateTime<Utc>,
) -> Result<bool, sqlx::Error> {
    let row = sqlx::query_as::<_, AccountRow>(&format!(
        "INSERT INTO accounts (user_id, display_name, created_at) VALUES ($1, $2, $3)
         ON CONFLICT (user_id) DO NOTHING RETURNING {ACCOUNT_COLUMNS}"
    ))
    .bind(user_id)
    .bind(name)
    .bind(created_at)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let account = AccountResponse::try_from(row)?;
    enqueue(transaction, ACCOUNT_PROVISIONED_EVENT, &account).await?;
    Ok(true)
}

/// Queues an account event, next in that account's history.
pub(crate) async fn enqueue(
    transaction: &mut Transaction<'_, Postgres>,
    event_type: &str,
    account: &AccountResponse,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO outbox (event_type, aggregate_type, aggregate_id, sequence, payload)
         SELECT $1, $2, $3, COALESCE(MAX(sequence), 0) + 1, $4
         FROM outbox WHERE aggregate_type = $2 AND aggregate_id = $3",
    )
    .bind(event_type)
    .bind(AGGREGATE_TYPE)
    .bind(account.id.0)
    .bind(Json(account))
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn refused<E: Into<AccountError>>(error: E) -> CommandError<AccountError> {
    CommandError::Refused(error.into())
}

fn email_taken(error: sqlx::Error) -> CommandError<AccountError> {
    match error {
        sqlx::Error::Database(database) if database.constraint() == Some(EMAIL_CONSTRAINT) => {
            CommandError::Refused(AccountError::EmailTaken)
        }
        other => CommandError::Database(other),
    }
}

pub(crate) fn hash(value: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(value).expect("a request always serializes");
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(FromRow)]
pub(crate) struct AccountRow {
    user_id: Uuid,
    email: Option<String>,
    display_name: String,
    status: String,
    instance_role: String,
    created_at: DateTime<Utc>,
    activated_at: Option<DateTime<Utc>>,
    disabled_at: Option<DateTime<Utc>>,
}

impl TryFrom<AccountRow> for AccountResponse {
    type Error = sqlx::Error;

    fn try_from(row: AccountRow) -> Result<Self, Self::Error> {
        let status = match row.status.as_str() {
            "invited" => AccountStatus::Invited,
            "active" => AccountStatus::Active,
            "disabled" => AccountStatus::Disabled,
            other => {
                return Err(sqlx::Error::Decode(
                    format!("unknown account status {other:?}").into(),
                ));
            }
        };
        let instance_role = match row.instance_role.as_str() {
            "admin" => InstanceRole::Admin,
            _ => InstanceRole::Member,
        };
        Ok(Self {
            id: UserId(row.user_id),
            mrn: Mrn::new("user", row.user_id),
            email: row.email,
            display_name: row.display_name,
            status,
            instance_role,
            created_at: row.created_at,
            activated_at: row.activated_at,
            disabled_at: row.disabled_at,
        })
    }
}
