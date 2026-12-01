//! Service keys: credentials of background services (such as the worker's
//! placement planner) that the identity service exchanges for access tokens
//! limited to their scopes. A service token reaches no control-plane route.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Mrn, ServiceKeyId, ValidationError, capability};

/// Every service key starts with this marker.
pub const SERVICE_KEY_MARKER: &str = "mags_";
/// Length of the public lookup prefix inside a service key.
pub const SERVICE_KEY_PREFIX_LENGTH: usize = 8;
/// Length of the secret part of a service key.
pub const SERVICE_KEY_SECRET_LENGTH: usize = 40;
/// Longest accepted service key name.
pub const MAX_SERVICE_KEY_NAME_LENGTH: usize = 100;

/// What a service key's tokens may do. Read-only, and few, on purpose.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ServiceScope {
    /// Read analytics' metrics and estimates, every project's.
    #[serde(rename = "io.magentos.analytics.read")]
    AnalyticsRead,
}

impl ServiceScope {
    /// The scope's name, as access tokens carry it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AnalyticsRead => capability::ANALYTICS_READ,
        }
    }
}

/// `POST /identity/v1/service-keys`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IssueServiceKeyRequest {
    /// What the key is for, such as `placement-planner`.
    pub name: String,
    /// What its tokens may do; at least one.
    pub scopes: Vec<ServiceScope>,
    /// Seconds until the key expires; never when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_seconds: Option<u32>,
}

/// Checks a request: a name of 1 to 100 characters, and at least one scope.
pub fn validate_issue_service_key(request: &IssueServiceKeyRequest) -> Result<(), ValidationError> {
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > MAX_SERVICE_KEY_NAME_LENGTH {
        return Err(ValidationError::InvalidServiceKey(
            "name must be 1 to 100 characters",
        ));
    }
    if request.scopes.is_empty() {
        return Err(ValidationError::InvalidServiceKey(
            "a service key needs at least one scope",
        ));
    }
    if request.expires_in_seconds == Some(0) {
        return Err(ValidationError::InvalidServiceKey(
            "expires_in_seconds must be above 0",
        ));
    }
    Ok(())
}

/// A service key, without its secret except in the response that issued it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ServiceKeyResponse {
    /// The key.
    pub id: ServiceKeyId,
    /// Its resource name, the `sub` of its tokens.
    pub mrn: Mrn,
    /// What it is for.
    pub name: String,
    /// What its tokens may do.
    pub scopes: Vec<ServiceScope>,
    /// The public lookup prefix.
    pub prefix: String,
    /// When it was issued.
    pub created_at: DateTime<Utc>,
    /// When it expires.
    pub expires_at: Option<DateTime<Utc>>,
    /// When it was revoked.
    pub revoked_at: Option<DateTime<Utc>>,
    /// The key itself, in the response that issued it only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// `GET /identity/v1/service-keys`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListServiceKeysResponse {
    /// Every service key, oldest first.
    pub keys: Vec<ServiceKeyResponse>,
}

/// The lookup prefix of a well-formed service key, or `None`: a key is
/// `mags_<8 base62>_<40 base62>`.
pub fn service_key_prefix(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(SERVICE_KEY_MARKER)?;
    let (prefix, secret) = rest.split_once('_')?;
    let base62 = |part: &str, length: usize| {
        part.len() == length && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    (base62(prefix, SERVICE_KEY_PREFIX_LENGTH) && base62(secret, SERVICE_KEY_SECRET_LENGTH))
        .then_some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_needs_a_name_and_a_scope() {
        let valid = IssueServiceKeyRequest {
            name: "placement-planner".to_owned(),
            scopes: vec![ServiceScope::AnalyticsRead],
            expires_in_seconds: None,
        };
        assert_eq!(validate_issue_service_key(&valid), Ok(()));
        for invalid in [
            IssueServiceKeyRequest {
                name: " ".to_owned(),
                ..valid.clone()
            },
            IssueServiceKeyRequest {
                scopes: Vec::new(),
                ..valid.clone()
            },
            IssueServiceKeyRequest {
                expires_in_seconds: Some(0),
                ..valid.clone()
            },
        ] {
            assert!(validate_issue_service_key(&invalid).is_err(), "{invalid:?}");
        }
        assert_eq!(
            serde_json::to_value(ServiceScope::AnalyticsRead).unwrap(),
            "io.magentos.analytics.read"
        );
    }

    #[test]
    fn only_a_well_formed_key_has_a_prefix() {
        let key = format!("mags_{}_{}", "a".repeat(8), "b".repeat(40));
        assert_eq!(service_key_prefix(&key), Some("aaaaaaaa"));
        assert_eq!(service_key_prefix(&key.replace("mags_", "mag_")), None);
        assert_eq!(service_key_prefix("mags_short_x"), None);
        // An agent key is never taken for a service key, nor the reverse.
        assert_eq!(
            crate::agent_token_prefix(&format!("mag_{}_{}", "a".repeat(8), "b".repeat(32))),
            Some("aaaaaaaa")
        );
        assert_eq!(crate::agent_token_prefix(&key), None);
    }
}
