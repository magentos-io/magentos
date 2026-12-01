//! Settings, read only from the environment.
//!
//! The standalone binary and the API's in-process worker read the same
//! variables, so both run with the same settings.

use std::time::Duration;

use magentos_domain::RetryPolicy;
use thiserror::Error;

/// Variable holding how many deliveries one worker handles at once.
pub const CONCURRENCY_VARIABLE: &str = "MAGENTOS_WORKER_CONCURRENCY";
/// Variable holding how long an idle worker waits before it looks again.
pub const POLL_INTERVAL_VARIABLE: &str = "MAGENTOS_WORKER_POLL_INTERVAL_SECONDS";
/// Variable holding how long a claim lasts before the row is redelivered.
pub const VISIBILITY_TIMEOUT_VARIABLE: &str = "MAGENTOS_WORKER_VISIBILITY_TIMEOUT_SECONDS";
/// Variable holding how many attempts a delivery gets before it is dead-lettered.
pub const MAX_ATTEMPTS_VARIABLE: &str = "MAGENTOS_WORKER_MAX_ATTEMPTS";
/// Variable holding the delay after the first failed attempt.
pub const RETRY_INITIAL_VARIABLE: &str = "MAGENTOS_WORKER_RETRY_INITIAL_SECONDS";
/// Variable holding the longest delay between two attempts.
pub const RETRY_MAX_VARIABLE: &str = "MAGENTOS_WORKER_RETRY_MAX_SECONDS";
/// Variable holding how often lapsed leases are looked for.
pub const LEASE_SWEEP_VARIABLE: &str = "MAGENTOS_WORKER_LEASE_SWEEP_SECONDS";

const DEFAULT_CONCURRENCY: u32 = 4;
const DEFAULT_POLL_INTERVAL_SECONDS: u32 = 1;
const DEFAULT_VISIBILITY_TIMEOUT_SECONDS: u32 = 60;
const DEFAULT_MAX_ATTEMPTS: u32 = 8;
const DEFAULT_RETRY_INITIAL_SECONDS: u32 = 5;
const DEFAULT_RETRY_MAX_SECONDS: u32 = 600;
const DEFAULT_LEASE_SWEEP_SECONDS: u32 = 30;

/// How a worker claims, paces, and retries deliveries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkerSettings {
    /// Rows claimed per batch, all handled at once.
    pub concurrency: u32,
    /// Pause after a claim that found nothing due.
    pub poll_interval: Duration,
    /// How long a claim lasts. A row whose claim lapses is redelivered, and
    /// its handler gets most of this time to finish.
    pub visibility_timeout: Duration,
    /// Backoff after a failed attempt, and when to give up.
    pub retry: RetryPolicy,
    /// How often lapsed leases are recorded, at the latest: a claim that
    /// takes a task over records its lapse at once.
    pub lease_sweep_interval: Duration,
}

impl Default for WorkerSettings {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            poll_interval: seconds(DEFAULT_POLL_INTERVAL_SECONDS),
            visibility_timeout: seconds(DEFAULT_VISIBILITY_TIMEOUT_SECONDS),
            retry: RetryPolicy {
                initial_delay: seconds(DEFAULT_RETRY_INITIAL_SECONDS),
                max_delay: seconds(DEFAULT_RETRY_MAX_SECONDS),
                max_attempts: DEFAULT_MAX_ATTEMPTS,
            },
            lease_sweep_interval: seconds(DEFAULT_LEASE_SWEEP_SECONDS),
        }
    }
}

/// Why the environment does not describe usable settings.
///
/// Messages name variables, never their values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// The variable is set to something other than a whole number above zero.
    #[error("{0} must be a whole number greater than zero")]
    NotAPositiveNumber(&'static str),
    /// The first retry would wait longer than the longest allowed delay.
    #[error("{RETRY_INITIAL_VARIABLE} must not exceed {RETRY_MAX_VARIABLE}")]
    RetryDelaysOutOfOrder,
    /// The variable does not name a JetStream stream: it is empty or holds
    /// whitespace, `.`, `*`, `>`, or a path separator.
    #[error("{0} must be a JetStream stream name, without spaces, '.', '*', '>', '/' or '\\'")]
    InvalidStreamName(&'static str),
}

impl WorkerSettings {
    /// Reads the settings from the process environment. Unset or blank
    /// variables keep their defaults.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|variable| std::env::var(variable).ok())
    }

    /// Reads the settings through `lookup`, which returns a variable's raw value.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let read = |variable, default| read_positive(&lookup, variable, default);

        let initial_delay = read(RETRY_INITIAL_VARIABLE, DEFAULT_RETRY_INITIAL_SECONDS)?;
        let max_delay = read(RETRY_MAX_VARIABLE, DEFAULT_RETRY_MAX_SECONDS)?;
        if initial_delay > max_delay {
            return Err(ConfigError::RetryDelaysOutOfOrder);
        }

        Ok(Self {
            concurrency: read(CONCURRENCY_VARIABLE, DEFAULT_CONCURRENCY)?,
            poll_interval: seconds(read(POLL_INTERVAL_VARIABLE, DEFAULT_POLL_INTERVAL_SECONDS)?),
            visibility_timeout: seconds(read(
                VISIBILITY_TIMEOUT_VARIABLE,
                DEFAULT_VISIBILITY_TIMEOUT_SECONDS,
            )?),
            retry: RetryPolicy {
                initial_delay: seconds(initial_delay),
                max_delay: seconds(max_delay),
                max_attempts: read(MAX_ATTEMPTS_VARIABLE, DEFAULT_MAX_ATTEMPTS)?,
            },
            lease_sweep_interval: seconds(read(LEASE_SWEEP_VARIABLE, DEFAULT_LEASE_SWEEP_SECONDS)?),
        })
    }
}

/// Reads a whole number above zero from `variable`; unset or blank keeps
/// `default`.
pub(crate) fn read_positive(
    lookup: &impl Fn(&str) -> Option<String>,
    variable: &'static str,
    default: u32,
) -> Result<u32, ConfigError> {
    match read_text(lookup, variable) {
        None => Ok(default),
        Some(value) => value
            .parse::<u32>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or(ConfigError::NotAPositiveNumber(variable)),
    }
}

/// Reads `variable` trimmed; unset or blank reads as `None`.
pub(crate) fn read_text(
    lookup: &impl Fn(&str) -> Option<String>,
    variable: &str,
) -> Option<String> {
    lookup(variable)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

pub(crate) fn seconds(value: u32) -> Duration {
    Duration::from_secs(u64::from(value))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use super::{
        CONCURRENCY_VARIABLE, ConfigError, MAX_ATTEMPTS_VARIABLE, POLL_INTERVAL_VARIABLE,
        RETRY_INITIAL_VARIABLE, RETRY_MAX_VARIABLE, VISIBILITY_TIMEOUT_VARIABLE, WorkerSettings,
    };

    fn settings(variables: &[(&str, &str)]) -> Result<WorkerSettings, ConfigError> {
        let variables: HashMap<String, String> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        WorkerSettings::from_lookup(|name| variables.get(name).cloned())
    }

    #[test]
    fn unset_and_blank_variables_keep_the_defaults() {
        assert_eq!(settings(&[]).unwrap(), WorkerSettings::default());
        assert_eq!(
            settings(&[(CONCURRENCY_VARIABLE, "  ")]).unwrap(),
            WorkerSettings::default()
        );
    }

    #[test]
    fn every_variable_overrides_its_default() {
        let settings = settings(&[
            (CONCURRENCY_VARIABLE, "2"),
            (POLL_INTERVAL_VARIABLE, "3"),
            (VISIBILITY_TIMEOUT_VARIABLE, "30"),
            (MAX_ATTEMPTS_VARIABLE, "5"),
            (RETRY_INITIAL_VARIABLE, " 10\n"),
            (RETRY_MAX_VARIABLE, "120"),
        ])
        .unwrap();

        assert_eq!(settings.concurrency, 2);
        assert_eq!(settings.poll_interval, Duration::from_secs(3));
        assert_eq!(settings.visibility_timeout, Duration::from_secs(30));
        assert_eq!(settings.retry.max_attempts, 5);
        assert_eq!(settings.retry.initial_delay, Duration::from_secs(10));
        assert_eq!(settings.retry.max_delay, Duration::from_secs(120));
    }

    #[test]
    fn refuses_zero_negative_and_non_numeric_values_naming_the_variable() {
        for variable in [
            CONCURRENCY_VARIABLE,
            POLL_INTERVAL_VARIABLE,
            VISIBILITY_TIMEOUT_VARIABLE,
            MAX_ATTEMPTS_VARIABLE,
            RETRY_INITIAL_VARIABLE,
            RETRY_MAX_VARIABLE,
        ] {
            for value in ["0", "-1", "1.5", "soon"] {
                let error = settings(&[(variable, value)]).unwrap_err();

                assert_eq!(error, ConfigError::NotAPositiveNumber(variable));
                assert!(error.to_string().contains(variable));
                assert!(!error.to_string().contains(value), "{value}");
            }
        }
    }

    #[test]
    fn refuses_a_first_delay_above_the_longest_delay() {
        assert_eq!(
            settings(&[(RETRY_INITIAL_VARIABLE, "60"), (RETRY_MAX_VARIABLE, "30")]),
            Err(ConfigError::RetryDelaysOutOfOrder)
        );
    }
}
