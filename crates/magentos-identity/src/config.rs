//! Settings, read only from the environment at startup.
//!
//! Everything that changes while the service runs, such as identity
//! providers, lives in its database instead.

use std::{net::SocketAddr, time::Duration};

use thiserror::Error;
use url::Url;

use crate::secrets::SecretBox;

/// Variable holding the PostgreSQL URL of the identity database.
pub const DATABASE_URL_VARIABLE: &str = "DATABASE_URL";
/// Variable holding the base64-encoded 32-byte root key that wraps secrets.
pub const SECRET_KEY_VARIABLE: &str = "MAGENTOS_IDENTITY_SECRET_KEY";
/// Variable holding the version recorded with secrets wrapped by that key.
pub const SECRET_KEY_VERSION_VARIABLE: &str = "MAGENTOS_IDENTITY_SECRET_KEY_VERSION";
/// Variable holding the address the HTTP server listens on.
pub const BIND_ADDRESS_VARIABLE: &str = "MAGENTOS_IDENTITY_BIND_ADDRESS";
/// Variable holding the service's public URL, also the tokens' issuer.
pub const PUBLIC_URL_VARIABLE: &str = "MAGENTOS_IDENTITY_PUBLIC_URL";
/// Variable holding how long an access token lasts.
pub const ACCESS_TOKEN_TTL_VARIABLE: &str = "MAGENTOS_ACCESS_TOKEN_TTL_SECONDS";
/// Variable holding how long one key signs before the next takes over.
pub const KEY_ROTATION_VARIABLE: &str = "MAGENTOS_SIGNING_KEY_ROTATION_DAYS";

const DEFAULT_BIND_ADDRESS: &str = "0.0.0.0:8085";
const DEFAULT_SECRET_KEY_VERSION: &str = "v1";
const DEFAULT_ACCESS_TOKEN_TTL_SECONDS: u64 = 300;
/// Bounds of the access token lifetime: long enough to be worth exchanging,
/// short enough that revocation takes effect soon.
const ACCESS_TOKEN_TTL_SECONDS: (u64, u64) = (60, 3600);
const DEFAULT_KEY_ROTATION_DAYS: u64 = 30;
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

/// Why the environment does not describe a usable service.
///
/// Messages name variables, never their values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// A required variable is unset or blank.
    #[error("{0} must be set")]
    Missing(&'static str),
    /// A variable holds something the service cannot use.
    #[error("{variable} {expected}")]
    Invalid {
        /// The variable.
        variable: &'static str,
        /// What it must hold.
        expected: &'static str,
    },
}

/// How the identity service runs.
#[derive(Clone, Debug)]
pub struct IdentitySettings {
    /// PostgreSQL URL of the identity database.
    pub database_url: String,
    /// Wraps the secrets the service stores, such as its signing keys.
    pub secrets: SecretBox,
    /// Where the HTTP server listens.
    pub bind_address: SocketAddr,
    /// Public URL of the service, the `iss` of its tokens.
    pub public_url: Url,
    /// How long an access token lasts.
    pub access_token_ttl: Duration,
    /// How long one signing key signs before the next takes over.
    pub key_rotation: Duration,
}

impl IdentitySettings {
    /// Reads the settings from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|variable| std::env::var(variable).ok())
    }

    /// Reads the settings through `lookup`, which returns a variable's raw value.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let text = |variable: &str| {
            lookup(variable)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let required =
            |variable: &'static str| text(variable).ok_or(ConfigError::Missing(variable));
        let invalid = |variable, expected| ConfigError::Invalid { variable, expected };

        let secrets = SecretBox::from_base64(
            &required(SECRET_KEY_VARIABLE)?,
            text(SECRET_KEY_VERSION_VARIABLE)
                .unwrap_or_else(|| DEFAULT_SECRET_KEY_VERSION.to_owned()),
        )
        .map_err(|_| {
            invalid(
                SECRET_KEY_VARIABLE,
                "must be a base64-encoded 32-byte key; generate one with: openssl rand -base64 32",
            )
        })?;
        let bind_address = text(BIND_ADDRESS_VARIABLE)
            .unwrap_or_else(|| DEFAULT_BIND_ADDRESS.to_owned())
            .parse()
            .map_err(|_| invalid(BIND_ADDRESS_VARIABLE, "must be a socket address"))?;
        let public_url = Url::parse(&required(PUBLIC_URL_VARIABLE)?)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https") && url.query().is_none())
            .ok_or_else(|| invalid(PUBLIC_URL_VARIABLE, "must be an http or https URL"))?;

        let number = |variable: &'static str, default: u64, expected| match text(variable) {
            None => Ok(default),
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|number| *number > 0)
                .ok_or(invalid(variable, expected)),
        };
        let ttl = number(
            ACCESS_TOKEN_TTL_VARIABLE,
            DEFAULT_ACCESS_TOKEN_TTL_SECONDS,
            "must be a number of seconds from 60 to 3600",
        )?;
        let (shortest, longest) = ACCESS_TOKEN_TTL_SECONDS;
        if !(shortest..=longest).contains(&ttl) {
            return Err(invalid(
                ACCESS_TOKEN_TTL_VARIABLE,
                "must be a number of seconds from 60 to 3600",
            ));
        }
        let rotation_days = number(
            KEY_ROTATION_VARIABLE,
            DEFAULT_KEY_ROTATION_DAYS,
            "must be a whole number of days above zero",
        )?;

        Ok(Self {
            database_url: required(DATABASE_URL_VARIABLE)?,
            secrets,
            bind_address,
            public_url,
            access_token_ttl: Duration::from_secs(ttl),
            key_rotation: Duration::from_secs(rotation_days.saturating_mul(SECONDS_PER_DAY)),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use super::{
        ACCESS_TOKEN_TTL_VARIABLE, ConfigError, DATABASE_URL_VARIABLE, IdentitySettings,
        KEY_ROTATION_VARIABLE, PUBLIC_URL_VARIABLE, SECRET_KEY_VARIABLE,
    };

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn settings(overrides: &[(&str, &str)]) -> Result<IdentitySettings, ConfigError> {
        let mut variables: HashMap<String, String> = [
            (
                DATABASE_URL_VARIABLE,
                "postgres://localhost/magentos_identity",
            ),
            (SECRET_KEY_VARIABLE, KEY),
            (PUBLIC_URL_VARIABLE, "https://identity.example.com"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        for (name, value) in overrides {
            variables.insert((*name).to_owned(), (*value).to_owned());
        }
        IdentitySettings::from_lookup(|name| variables.get(name).cloned())
    }

    #[test]
    fn defaults_fill_in_what_is_optional() {
        let settings = settings(&[]).unwrap();

        assert_eq!(settings.bind_address.to_string(), "0.0.0.0:8085");
        assert_eq!(
            settings.public_url.as_str(),
            "https://identity.example.com/"
        );
        assert_eq!(settings.access_token_ttl, Duration::from_secs(300));
        assert_eq!(
            settings.key_rotation,
            Duration::from_secs(30 * 24 * 60 * 60)
        );
    }

    #[test]
    fn required_variables_are_named_when_missing() {
        for variable in [
            DATABASE_URL_VARIABLE,
            SECRET_KEY_VARIABLE,
            PUBLIC_URL_VARIABLE,
        ] {
            assert_eq!(
                settings(&[(variable, " ")]).unwrap_err(),
                ConfigError::Missing(variable)
            );
        }
    }

    #[test]
    fn refuses_unusable_values_without_echoing_them() {
        for (variable, value) in [
            (SECRET_KEY_VARIABLE, "c2hvcnQ="),
            (PUBLIC_URL_VARIABLE, "ftp://identity.example.com"),
            (PUBLIC_URL_VARIABLE, "https://identity.example.com/?x=1"),
            (ACCESS_TOKEN_TTL_VARIABLE, "59"),
            (ACCESS_TOKEN_TTL_VARIABLE, "3601"),
            (ACCESS_TOKEN_TTL_VARIABLE, "soon"),
            (KEY_ROTATION_VARIABLE, "0"),
        ] {
            let error = settings(&[(variable, value)]).unwrap_err();

            assert!(
                matches!(error, ConfigError::Invalid { variable: named, .. } if named == variable),
                "{variable}={value}: {error}"
            );
            assert!(!error.to_string().contains(value), "{value}");
        }
    }
}
