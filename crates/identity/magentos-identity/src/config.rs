//! Settings, read only from the environment at startup.
//!
//! Everything that changes while the service runs, such as identity
//! providers, lives in its database instead.

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use thiserror::Error;
use url::Url;

use crate::{
    events::{CONSUMER_NAME, EventSettings},
    routes::PATH_PREFIX,
    secrets::SecretBox,
    token::OperatorToken,
};

/// Variable holding the PostgreSQL URL of the identity database.
pub const DATABASE_URL_VARIABLE: &str = "DATABASE_URL";
/// Variable holding the base64-encoded 32-byte root key that wraps secrets.
pub const SECRET_KEY_VARIABLE: &str = "MAGENTOS_IDENTITY_SECRET_KEY";
/// Variable holding the version recorded with secrets wrapped by that key.
pub const SECRET_KEY_VERSION_VARIABLE: &str = "MAGENTOS_IDENTITY_SECRET_KEY_VERSION";
/// Variable holding the address the HTTP server listens on.
pub const BIND_ADDRESS_VARIABLE: &str = "MAGENTOS_IDENTITY_BIND_ADDRESS";
/// Variable holding the base URL the service is reached at from outside, such
/// as the API that forwards `/identity` to it. The tokens' issuer is
/// `<public URL>/identity`.
pub const PUBLIC_URL_VARIABLE: &str = "MAGENTOS_IDENTITY_PUBLIC_URL";
/// Variable holding the bootstrap operator token, if any.
pub const OPERATOR_TOKEN_VARIABLE: &str = "MAGENTOS_OPERATOR_TOKEN";
/// Variable that, set to `true`, keeps the operator token working once
/// people sign in through providers. For recovering access only.
pub const OPERATOR_TOKEN_RECOVERY_VARIABLE: &str = "MAGENTOS_OPERATOR_TOKEN_RECOVERY";
/// Variable holding the NATS URL of the control plane's events.
pub const NATS_URL_VARIABLE: &str = "MAGENTOS_NATS_URL";
/// Variable holding the JetStream stream of those events.
pub const EVENT_STREAM_VARIABLE: &str = "MAGENTOS_EVENT_STREAM";
/// Variable holding the name of the service's durable consumer.
pub const EVENT_CONSUMER_VARIABLE: &str = "MAGENTOS_EVENT_CONSUMER";
/// Variable holding how long an access token lasts.
pub const ACCESS_TOKEN_TTL_VARIABLE: &str = "MAGENTOS_ACCESS_TOKEN_TTL_SECONDS";
/// Variable holding how long one key signs before the next takes over.
pub const KEY_ROTATION_VARIABLE: &str = "MAGENTOS_SIGNING_KEY_ROTATION_DAYS";
/// Variable naming the TOML file of the deployment's identity providers.
pub const PROVIDERS_FILE_VARIABLE: &str = "MAGENTOS_IDENTITY_PROVIDERS_FILE";
/// Variable holding the comma-separated emails of those who administer the
/// deployment once they sign in.
pub const BOOTSTRAP_ADMINS_VARIABLE: &str = "MAGENTOS_BOOTSTRAP_ADMIN_EMAILS";
/// Variable holding the comma-separated URLs of web consoles served from
/// another origin, which may receive sign-in codes.
pub const CONSOLE_URL_VARIABLE: &str = "MAGENTOS_CONSOLE_URL";
/// Variable holding the comma-separated URLs of the MCP endpoints that
/// connected clients may ask tokens for (`resource`); unset accepts any URL.
pub const OAUTH_RESOURCES_VARIABLE: &str = "MAGENTOS_OAUTH_RESOURCES";
/// Variable holding how long an unused session lasts.
pub const SESSION_IDLE_TIMEOUT_VARIABLE: &str = "MAGENTOS_SESSION_IDLE_TIMEOUT_SECONDS";
/// Variable holding how long a session lasts at most.
pub const SESSION_MAX_LIFETIME_VARIABLE: &str = "MAGENTOS_SESSION_MAX_LIFETIME_SECONDS";

const DEFAULT_BIND_ADDRESS: &str = "0.0.0.0:8085";
const DEFAULT_SECRET_KEY_VERSION: &str = "v1";
const DEFAULT_ACCESS_TOKEN_TTL_SECONDS: u64 = 300;
/// Bounds of the access token lifetime: long enough to be worth exchanging,
/// short enough that revocation takes effect soon.
const ACCESS_TOKEN_TTL_SECONDS: (u64, u64) = (60, 3600);
const DEFAULT_KEY_ROTATION_DAYS: u64 = 30;
const DEFAULT_EVENT_STREAM: &str = "MAGENTOS_EVENTS";
/// Shortest operator token accepted, as in the control plane before.
pub const MIN_OPERATOR_TOKEN_LENGTH: usize = 32;
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
const DEFAULT_SESSION_IDLE_TIMEOUT_SECONDS: u64 = 14 * SECONDS_PER_DAY;
const DEFAULT_SESSION_MAX_LIFETIME_SECONDS: u64 = 90 * SECONDS_PER_DAY;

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
    /// The `iss` of its tokens: `<public URL>/identity`.
    pub issuer: Url,
    /// The bootstrap operator token, if one is configured.
    pub operator_token: Option<OperatorToken>,
    /// Whether the operator token works once people sign in through
    /// providers.
    pub operator_recovery: bool,
    /// Where the control plane's events come from; without them the service
    /// knows only the agents imported or already recorded.
    pub events: Option<EventSettings>,
    /// How long an access token lasts.
    pub access_token_ttl: Duration,
    /// How long one signing key signs before the next takes over.
    pub key_rotation: Duration,
    /// The TOML file of the deployment's identity providers; none turns
    /// sign-in off.
    pub providers_file: Option<PathBuf>,
    /// Lower-cased emails of those who administer the deployment.
    pub bootstrap_admins: Vec<String>,
    /// Origins besides the public URL's that may receive sign-in codes.
    pub console_origins: Vec<url::Origin>,
    /// The resources connected clients may ask tokens for; empty accepts any.
    pub oauth_resources: Vec<String>,
    /// How long an unused session lasts.
    pub session_idle_timeout: Duration,
    /// How long a session lasts at most.
    pub session_max_lifetime: Duration,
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
        let mut issuer = Url::parse(&required(PUBLIC_URL_VARIABLE)?)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https") && url.query().is_none())
            .ok_or_else(|| invalid(PUBLIC_URL_VARIABLE, "must be an http or https URL"))?;
        let path = format!("{}{PATH_PREFIX}", issuer.path().trim_end_matches('/'));
        issuer.set_path(&path);
        let operator_token = match text(OPERATOR_TOKEN_VARIABLE) {
            None => None,
            Some(token) if token.chars().count() >= MIN_OPERATOR_TOKEN_LENGTH => {
                Some(OperatorToken::new(&token))
            }
            Some(_) => {
                return Err(invalid(
                    OPERATOR_TOKEN_VARIABLE,
                    "must be at least 32 characters",
                ));
            }
        };
        let operator_recovery = match text(OPERATOR_TOKEN_RECOVERY_VARIABLE).as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => {
                return Err(invalid(
                    OPERATOR_TOKEN_RECOVERY_VARIABLE,
                    "must be true or false",
                ));
            }
        };
        let events = text(NATS_URL_VARIABLE).map(|url| EventSettings {
            url,
            stream: text(EVENT_STREAM_VARIABLE).unwrap_or_else(|| DEFAULT_EVENT_STREAM.to_owned()),
            consumer: text(EVENT_CONSUMER_VARIABLE).unwrap_or_else(|| CONSUMER_NAME.to_owned()),
        });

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

        let bootstrap_admins = text(BOOTSTRAP_ADMINS_VARIABLE)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .map(|email| {
                magentos_contracts::normalize_email(email).map_err(|_| {
                    invalid(
                        BOOTSTRAP_ADMINS_VARIABLE,
                        "must be emails separated by commas",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let oauth_resources = text(OAUTH_RESOURCES_VARIABLE)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| {
                Url::parse(url)
                    .ok()
                    .filter(|url| matches!(url.scheme(), "http" | "https"))
                    .map(|url| url.to_string())
                    .ok_or_else(|| {
                        invalid(
                            OAUTH_RESOURCES_VARIABLE,
                            "must be http or https URLs separated by commas",
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let console_origins = text(CONSOLE_URL_VARIABLE)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| {
                Url::parse(url)
                    .ok()
                    .filter(|url| matches!(url.scheme(), "http" | "https"))
                    .map(|url| url.origin())
                    .ok_or_else(|| {
                        invalid(
                            CONSOLE_URL_VARIABLE,
                            "must be http or https URLs separated by commas",
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let idle = number(
            SESSION_IDLE_TIMEOUT_VARIABLE,
            DEFAULT_SESSION_IDLE_TIMEOUT_SECONDS,
            "must be a number of seconds above zero",
        )?;
        let lifetime = number(
            SESSION_MAX_LIFETIME_VARIABLE,
            DEFAULT_SESSION_MAX_LIFETIME_SECONDS,
            "must be a number of seconds above zero, and at least the idle timeout",
        )?;
        if lifetime < idle {
            return Err(invalid(
                SESSION_MAX_LIFETIME_VARIABLE,
                "must be a number of seconds above zero, and at least the idle timeout",
            ));
        }

        Ok(Self {
            database_url: required(DATABASE_URL_VARIABLE)?,
            secrets,
            bind_address,
            issuer,
            operator_token,
            operator_recovery,
            events,
            access_token_ttl: Duration::from_secs(ttl),
            key_rotation: Duration::from_secs(rotation_days.saturating_mul(SECONDS_PER_DAY)),
            providers_file: text(PROVIDERS_FILE_VARIABLE).map(PathBuf::from),
            bootstrap_admins,
            console_origins,
            oauth_resources,
            session_idle_timeout: Duration::from_secs(idle),
            session_max_lifetime: Duration::from_secs(lifetime),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use super::{
        ACCESS_TOKEN_TTL_VARIABLE, BOOTSTRAP_ADMINS_VARIABLE, CONSOLE_URL_VARIABLE, ConfigError,
        DATABASE_URL_VARIABLE, IdentitySettings, KEY_ROTATION_VARIABLE, NATS_URL_VARIABLE,
        OPERATOR_TOKEN_RECOVERY_VARIABLE, OPERATOR_TOKEN_VARIABLE, PUBLIC_URL_VARIABLE,
        SECRET_KEY_VARIABLE, SESSION_IDLE_TIMEOUT_VARIABLE, SESSION_MAX_LIFETIME_VARIABLE,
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
            settings.issuer.as_str(),
            "https://identity.example.com/identity"
        );
        assert!(settings.operator_token.is_none());
        assert_eq!(settings.events, None);
        assert_eq!(settings.access_token_ttl, Duration::from_secs(300));
        assert_eq!(
            settings.key_rotation,
            Duration::from_secs(30 * 24 * 60 * 60)
        );
        assert_eq!(settings.providers_file, None);
        assert!(settings.bootstrap_admins.is_empty());
        assert_eq!(
            settings.session_idle_timeout,
            Duration::from_secs(14 * 24 * 60 * 60)
        );
        assert_eq!(
            settings.session_max_lifetime,
            Duration::from_secs(90 * 24 * 60 * 60)
        );
    }

    #[test]
    fn reads_the_sign_in_settings() {
        let settings = settings(&[
            (
                BOOTSTRAP_ADMINS_VARIABLE,
                " Alice@Example.com , bob@example.com",
            ),
            (CONSOLE_URL_VARIABLE, "https://console.example.com/app"),
        ])
        .unwrap();

        assert_eq!(
            settings.bootstrap_admins,
            ["alice@example.com", "bob@example.com"]
        );
        assert_eq!(
            settings.console_origins,
            [url::Url::parse("https://console.example.com")
                .unwrap()
                .origin()]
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
            (OPERATOR_TOKEN_VARIABLE, "too-short"),
            (OPERATOR_TOKEN_RECOVERY_VARIABLE, "yes"),
            (BOOTSTRAP_ADMINS_VARIABLE, "alice@example.com,not-an-email"),
            (CONSOLE_URL_VARIABLE, "ftp://console.example.com"),
            (SESSION_IDLE_TIMEOUT_VARIABLE, "0"),
            (SESSION_MAX_LIFETIME_VARIABLE, "60"),
        ] {
            let error = settings(&[(variable, value)]).unwrap_err();

            assert!(
                matches!(error, ConfigError::Invalid { variable: named, .. } if named == variable),
                "{variable}={value}: {error}"
            );
            assert!(!error.to_string().contains(value), "{value}");
        }
    }

    #[test]
    fn the_issuer_sits_under_the_public_path() {
        let settings = settings(&[
            (PUBLIC_URL_VARIABLE, "http://127.0.0.1:8080/magentos/"),
            (NATS_URL_VARIABLE, "nats://nats:4222"),
        ])
        .unwrap();

        assert_eq!(
            settings.issuer.as_str(),
            "http://127.0.0.1:8080/magentos/identity"
        );
        let events = settings.events.unwrap();
        assert_eq!(events.stream, "MAGENTOS_EVENTS");
        assert_eq!(events.consumer, "magentos-identity");
    }
}
