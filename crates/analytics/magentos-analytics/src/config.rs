//! Settings, read only from the environment at startup.

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use thiserror::Error;
use url::Url;

/// Variable holding the PostgreSQL URL of the analytics database.
pub const DATABASE_URL_VARIABLE: &str = "DATABASE_URL";
/// Variable holding the address the HTTP server listens on.
pub const BIND_ADDRESS_VARIABLE: &str = "MAGENTOS_ANALYTICS_BIND_ADDRESS";
/// Variable holding the identity service's URL, whose access tokens callers
/// present.
pub const IDENTITY_URL_VARIABLE: &str = "MAGENTOS_IDENTITY_URL";
/// Variable holding the `iss` of those tokens; by default the identity URL
/// followed by `/identity`.
pub const IDENTITY_ISSUER_VARIABLE: &str = "MAGENTOS_IDENTITY_ISSUER";
/// Variable holding the NATS URL of the control plane's events.
pub const NATS_URL_VARIABLE: &str = "MAGENTOS_NATS_URL";
/// Seconds between two refreshes of the rollups.
pub const ROLLUP_SECONDS_VARIABLE: &str = "MAGENTOS_ANALYTICS_ROLLUP_SECONDS";
const DEFAULT_ROLLUP_SECONDS: u64 = 10;
/// How often alert rules are evaluated and estimates published, in seconds.
pub const EVALUATE_SECONDS_VARIABLE: &str = "MAGENTOS_ANALYTICS_EVALUATE_SECONDS";
const DEFAULT_EVALUATE_SECONDS: u64 = 60;
/// How many days OpenTelemetry points are kept.
pub const POINT_RETENTION_DAYS_VARIABLE: &str = "MAGENTOS_ANALYTICS_POINT_RETENTION_DAYS";
const DEFAULT_POINT_RETENTION_DAYS: u64 = 30;
/// Where daily exports go: `s3://bucket/prefix` or `file:///path`.
pub const EXPORT_URL_VARIABLE: &str = "MAGENTOS_ANALYTICS_EXPORT_URL";
/// How many hours after a day ends it is exported.
pub const EXPORT_DELAY_HOURS_VARIABLE: &str = "MAGENTOS_ANALYTICS_EXPORT_DELAY_HOURS";
const DEFAULT_EXPORT_DELAY_HOURS: u64 = 2;
/// A directory of TOML files that add or replace metrics.
pub const METRICS_DIR_VARIABLE: &str = "MAGENTOS_ANALYTICS_METRICS_DIR";
/// Variable holding the JetStream stream of those events.
pub const EVENT_STREAM_VARIABLE: &str = "MAGENTOS_EVENT_STREAM";
/// Variable holding the name of the service's durable consumer.
pub const EVENT_CONSUMER_VARIABLE: &str = "MAGENTOS_EVENT_CONSUMER";

const DEFAULT_BIND_ADDRESS: &str = "0.0.0.0:8086";
const DEFAULT_EVENT_STREAM: &str = "MAGENTOS_EVENTS";
/// Default name of the durable consumer, shared by the replicas of one
/// deployment.
pub const DEFAULT_EVENT_CONSUMER: &str = "magentos-analytics";

/// Where the events come from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventSettings {
    /// NATS server URL.
    pub url: String,
    /// The JetStream stream the control plane's worker publishes to.
    pub stream: String,
    /// The durable consumer's name.
    pub consumer: String,
}

/// Everything the service needs to start.
#[derive(Clone, Debug)]
pub struct AnalyticsSettings {
    /// The analytics database.
    pub database_url: String,
    /// Where the HTTP server listens.
    pub bind_address: SocketAddr,
    /// The identity service.
    pub identity_url: Url,
    /// The `iss` of its access tokens.
    pub identity_issuer: String,
    /// The bus, when `MAGENTOS_NATS_URL` turns ingestion on.
    pub events: Option<EventSettings>,
    /// Where a deployment's own metric definitions are, if anywhere.
    pub metrics_dir: Option<PathBuf>,
    /// How often the rollups are refreshed.
    pub rollup_interval: Duration,
    /// How often alert rules are evaluated and estimates published.
    pub evaluate_interval: Duration,
    /// How long OpenTelemetry points, and their raw events, are kept.
    pub point_retention: Duration,
    /// Daily exports, when `MAGENTOS_ANALYTICS_EXPORT_URL` turns them on.
    pub exports: Option<crate::exports::ExportSettings>,
}

/// Why the environment does not describe usable settings. Messages name
/// variables, never their values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// A required variable is unset or blank.
    #[error("{0} is required")]
    Missing(&'static str),
    /// A variable holds something unusable.
    #[error("{0} is not valid: {1}")]
    Invalid(&'static str, &'static str),
}

impl AnalyticsSettings {
    /// Reads the settings from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|variable| std::env::var(variable).ok())
    }

    /// Reads the settings through `lookup`, which returns a variable's value.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let read = |variable: &str| {
            lookup(variable)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let database_url =
            read(DATABASE_URL_VARIABLE).ok_or(ConfigError::Missing(DATABASE_URL_VARIABLE))?;
        let bind_address = read(BIND_ADDRESS_VARIABLE)
            .unwrap_or_else(|| DEFAULT_BIND_ADDRESS.to_owned())
            .parse()
            .map_err(|_| ConfigError::Invalid(BIND_ADDRESS_VARIABLE, "expected host:port"))?;
        let identity_url = read(IDENTITY_URL_VARIABLE)
            .ok_or(ConfigError::Missing(IDENTITY_URL_VARIABLE))
            .and_then(|value| {
                Url::parse(&value)
                    .ok()
                    .filter(|url| matches!(url.scheme(), "http" | "https"))
                    .ok_or(ConfigError::Invalid(
                        IDENTITY_URL_VARIABLE,
                        "expected an http or https URL",
                    ))
            })?;
        let identity_issuer = read(IDENTITY_ISSUER_VARIABLE)
            .unwrap_or_else(|| format!("{}/identity", identity_url.as_str().trim_end_matches('/')));
        let seconds = |variable: &'static str, default: u64| match read(variable) {
            None => Ok(Duration::from_secs(default)),
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|seconds| *seconds > 0)
                .map(Duration::from_secs)
                .ok_or(ConfigError::Invalid(
                    variable,
                    "expected a whole number of seconds above zero",
                )),
        };
        let rollup_interval = seconds(ROLLUP_SECONDS_VARIABLE, DEFAULT_ROLLUP_SECONDS)?;
        let evaluate_interval = seconds(EVALUATE_SECONDS_VARIABLE, DEFAULT_EVALUATE_SECONDS)?;
        let point_retention = match read(POINT_RETENTION_DAYS_VARIABLE) {
            None => DEFAULT_POINT_RETENTION_DAYS,
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|days| (1..=3650).contains(days))
                .ok_or(ConfigError::Invalid(
                    POINT_RETENTION_DAYS_VARIABLE,
                    "expected a whole number of days, 1 to 3650",
                ))?,
        };
        let point_retention = Duration::from_secs(point_retention * 24 * 60 * 60);
        let exports = match read(EXPORT_URL_VARIABLE) {
            None => None,
            Some(value) => {
                let url = Url::parse(&value)
                    .ok()
                    .filter(|url| matches!(url.scheme(), "s3" | "file"))
                    .ok_or(ConfigError::Invalid(
                        EXPORT_URL_VARIABLE,
                        "expected an s3:// or file:// URL",
                    ))?;
                let hours = match read(EXPORT_DELAY_HOURS_VARIABLE) {
                    None => DEFAULT_EXPORT_DELAY_HOURS,
                    Some(value) => value
                        .parse::<u64>()
                        .ok()
                        .filter(|hours| *hours <= 24 * 7)
                        .ok_or(ConfigError::Invalid(
                            EXPORT_DELAY_HOURS_VARIABLE,
                            "expected a whole number of hours, 0 to 168",
                        ))?,
                };
                Some(crate::exports::ExportSettings {
                    url,
                    delay: Duration::from_secs(hours * 60 * 60),
                })
            }
        };
        let events = read(NATS_URL_VARIABLE).map(|url| EventSettings {
            url,
            stream: read(EVENT_STREAM_VARIABLE).unwrap_or_else(|| DEFAULT_EVENT_STREAM.to_owned()),
            consumer: read(EVENT_CONSUMER_VARIABLE)
                .unwrap_or_else(|| DEFAULT_EVENT_CONSUMER.to_owned()),
        });
        Ok(Self {
            database_url,
            bind_address,
            identity_url,
            identity_issuer,
            events,
            metrics_dir: read(METRICS_DIR_VARIABLE).map(PathBuf::from),
            rollup_interval,
            evaluate_interval,
            point_retention,
            exports,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> Result<AnalyticsSettings, ConfigError> {
        let values: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        AnalyticsSettings::from_lookup(|variable| values.get(variable).cloned())
    }

    #[test]
    fn the_defaults_need_only_a_database_and_the_identity_service() {
        let settings = settings(&[
            (DATABASE_URL_VARIABLE, "postgres://db/magentos_analytics"),
            (IDENTITY_URL_VARIABLE, "http://identity:8085"),
        ])
        .unwrap();

        assert_eq!(settings.bind_address.port(), 8086);
        assert_eq!(settings.identity_issuer, "http://identity:8085/identity");
        assert_eq!(settings.events, None, "ingestion is off without NATS");
    }

    #[test]
    fn the_bus_turns_on_with_its_url() {
        let settings = settings(&[
            (DATABASE_URL_VARIABLE, "postgres://db/a"),
            (IDENTITY_URL_VARIABLE, "http://identity:8085"),
            (NATS_URL_VARIABLE, "nats://nats:4222"),
        ])
        .unwrap();

        assert_eq!(
            settings.events,
            Some(EventSettings {
                url: "nats://nats:4222".to_owned(),
                stream: "MAGENTOS_EVENTS".to_owned(),
                consumer: DEFAULT_EVENT_CONSUMER.to_owned(),
            })
        );
    }

    #[test]
    fn a_missing_or_bad_variable_is_named() {
        assert_eq!(
            settings(&[(IDENTITY_URL_VARIABLE, "http://identity")]).unwrap_err(),
            ConfigError::Missing(DATABASE_URL_VARIABLE)
        );
        assert!(matches!(
            settings(&[
                (DATABASE_URL_VARIABLE, "postgres://db/a"),
                (IDENTITY_URL_VARIABLE, "ftp://identity"),
            ]),
            Err(ConfigError::Invalid(IDENTITY_URL_VARIABLE, _))
        ));
    }
}
