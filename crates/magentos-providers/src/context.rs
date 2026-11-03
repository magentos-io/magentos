//! Per-request connection material handed to a tracker adapter.

use magentos_contracts::ConnectionAuthMethod;
use serde_json::Value;

use crate::ProviderError;

/// Credentials and settings of the connection that serves one tracker call.
///
/// The secret lives only for the duration of the call. `Debug` output is
/// redacted; never log, serialize, or return this value.
#[derive(Clone)]
pub struct TrackerContext {
    auth_method: ConnectionAuthMethod,
    provider_config: Value,
    secret: Option<String>,
}

impl TrackerContext {
    /// Builds a context from a connection's method, settings, and decrypted secret.
    pub fn new(
        auth_method: ConnectionAuthMethod,
        provider_config: Value,
        secret: Option<String>,
    ) -> Self {
        Self {
            auth_method,
            provider_config,
            secret,
        }
    }

    /// Credential method of the connection.
    pub fn auth_method(&self) -> ConnectionAuthMethod {
        self.auth_method
    }

    /// Returns a non-secret string setting from the connection's `provider_config`.
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.provider_config.get(key)?.as_str()
    }

    /// Returns the decrypted secret or reports that the connection has none.
    pub fn require_secret(&self) -> Result<&str, ProviderError> {
        self.secret
            .as_deref()
            .ok_or_else(|| ProviderError::InvalidRequest("the connection has no credential".into()))
    }
}

impl std::fmt::Debug for TrackerContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TrackerContext")
            .field("auth_method", &self.auth_method)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::ConnectionAuthMethod;
    use serde_json::json;

    use super::TrackerContext;
    use crate::ProviderError;

    #[test]
    fn debug_output_redacts_the_secret() {
        let context = TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": "https://git.example.com"}),
            Some("super-secret".to_owned()),
        );

        let rendered = format!("{context:?}");

        assert!(!rendered.contains("super-secret"), "{rendered}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
    }

    #[test]
    fn settings_are_read_as_strings_only() {
        let context = TrackerContext::new(
            ConnectionAuthMethod::OAuth,
            json!({"base_url": "https://git.example.com", "n": 3}),
            None,
        );

        assert_eq!(context.setting("base_url"), Some("https://git.example.com"));
        assert_eq!(context.setting("n"), None);
        assert_eq!(context.setting("missing"), None);
        assert!(matches!(
            context.require_secret(),
            Err(ProviderError::InvalidRequest(_))
        ));
    }
}
