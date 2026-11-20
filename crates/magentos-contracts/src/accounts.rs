//! User accounts, which the identity service owns. The control plane keeps a
//! read-only copy of each in `users`, fed by the `io.magentos.account.*`
//! events whose data is an [`AccountResponse`].

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Mrn, UserId, ValidationError, validate_name};

/// Longest email address accepted (RFC 5321's path limit).
const MAX_EMAIL_LENGTH: usize = 254;

/// The account's first event: an operator invited it, or it was imported.
pub const ACCOUNT_PROVISIONED_EVENT: &str = "io.magentos.account.provisioned.v1";
/// Its email, display name, or status changed.
pub const ACCOUNT_UPDATED_EVENT: &str = "io.magentos.account.updated.v1";
/// It may no longer sign in.
pub const ACCOUNT_DISABLED_EVENT: &str = "io.magentos.account.disabled.v1";
/// The `source` of every event the identity service records.
pub const IDENTITY_EVENT_SOURCE: &str = "/io.magentos/identity";

/// Where an account stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum AccountStatus {
    /// Created, and not signed in yet.
    Invited,
    /// Signed in at least once.
    Active,
    /// May no longer sign in.
    Disabled,
}

/// What a person may do across the deployment, before organization roles.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum InstanceRole {
    /// May do everything the operator token may.
    Admin,
    /// Reads only.
    #[default]
    Member,
}

/// Request for inviting a person.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAccountRequest {
    /// Their email address; stored lower-case, unique.
    pub email: String,
    /// The name shown for them: not blank, at most 200 characters.
    pub display_name: String,
}

/// Request for changing an account; an absent field is left alone.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateAccountRequest {
    /// A new email address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// A new display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// A person's account.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AccountResponse {
    /// The user, the same identifier the control plane's `users` use.
    pub id: UserId,
    /// Canonical external resource name, `mrn:io.magentos:user:<uuid>`.
    pub mrn: Mrn,
    /// Lower-case email address; absent for a user imported without one.
    pub email: Option<String>,
    /// The name shown for them.
    pub display_name: String,
    /// Where the account stands.
    pub status: AccountStatus,
    /// What they may do across the deployment, before organization roles.
    #[serde(default)]
    pub instance_role: InstanceRole,
    /// When it was created.
    pub created_at: DateTime<Utc>,
    /// When they first signed in.
    pub activated_at: Option<DateTime<Utc>>,
    /// When it was disabled.
    pub disabled_at: Option<DateTime<Utc>>,
}

/// Every account, oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListAccountsResponse {
    /// The accounts.
    pub accounts: Vec<AccountResponse>,
}

/// The email address in its stored form: trimmed and lower-case, or why it
/// is not one. Only the shape is checked; the identity provider proves the
/// address on first sign-in.
pub fn normalize_email(email: &str) -> Result<String, ValidationError> {
    let email = email.trim().to_lowercase();
    let valid = email.len() <= MAX_EMAIL_LENGTH
        && !email
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if valid {
        Ok(email)
    } else {
        Err(ValidationError::InvalidEmail)
    }
}

/// Verifies an invitation; returns the email in its stored form.
pub fn validate_create_account(request: &CreateAccountRequest) -> Result<String, ValidationError> {
    validate_name(&request.display_name)?;
    normalize_email(&request.email)
}

/// Verifies a change; returns the new email in its stored form, if any.
pub fn validate_update_account(
    request: &UpdateAccountRequest,
) -> Result<Option<String>, ValidationError> {
    if let Some(name) = &request.display_name {
        validate_name(name)?;
    }
    request.email.as_deref().map(normalize_email).transpose()
}

#[cfg(test)]
mod tests {
    use super::{ValidationError, normalize_email};

    #[test]
    fn an_email_is_stored_trimmed_and_lower_case() {
        assert_eq!(
            normalize_email("  Alice@Example.COM\n").unwrap(),
            "alice@example.com"
        );
    }

    #[test]
    fn an_email_needs_one_at_and_a_dotted_domain() {
        for invalid in [
            "",
            "alice",
            "@example.com",
            "alice@",
            "alice@example",
            "alice@.example.com",
            "alice@example.com.",
            "a@b@example.com",
            "al ice@example.com",
        ] {
            assert_eq!(
                normalize_email(invalid),
                Err(ValidationError::InvalidEmail),
                "{invalid:?}"
            );
        }
    }
}
