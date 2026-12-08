//! The secrets of the task a session works on: which process sees which, and
//! the redaction that keeps their values out of logs and prompts.
//!
//! They live in memory only. The runner's own environment never holds them:
//! each check gets them all, the harness only those whose exposure is
//! `harness`. Every line a harness or a check prints passes through the
//! [`Redactor`] before it reaches a log file, a quoted failure, or the prompt
//! of a fix round.

use std::{borrow::Cow, fmt};

use magentos_contracts::{SecretExposure, TaskSecret};

/// Shortest value fragment the redactor replaces: shorter ones would mangle
/// ordinary output and are no secret worth the name.
const MIN_REDACTED_CHARS: usize = 4;

/// The secrets of one task.
#[derive(Clone, Debug, Default)]
pub struct TaskSecrets {
    secrets: Vec<TaskSecret>,
}

impl TaskSecrets {
    /// No secret at all.
    pub const NONE: Self = Self {
        secrets: Vec::new(),
    };

    /// Holds `secrets`, as the API sent them.
    pub fn new(secrets: Vec<TaskSecret>) -> Self {
        Self { secrets }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// The names of the secrets.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.secrets.iter().map(|secret| secret.name.as_str())
    }

    /// The variables of a check: every secret.
    pub fn checks_env(&self) -> Vec<(String, String)> {
        self.env(|_| true)
    }

    /// The variables of the harness: the secrets the model may see.
    pub fn harness_env(&self) -> Vec<(String, String)> {
        self.env(|exposure| exposure == SecretExposure::Harness)
    }

    fn env(&self, shown: impl Fn(SecretExposure) -> bool) -> Vec<(String, String)> {
        self.secrets
            .iter()
            .filter(|secret| shown(secret.exposure))
            .map(|secret| (secret.name.as_str().to_owned(), secret.value.clone()))
            .collect()
    }

    /// The redactor of every value, whoever sees it.
    pub fn redactor(&self) -> Redactor {
        Redactor::new(&self.secrets)
    }
}

/// Replaces secret values in output with `[secret NAME]`.
#[derive(Clone, Default)]
pub struct Redactor {
    /// Value fragments and what replaces them, longest first, so that a value
    /// containing another is replaced whole.
    patterns: Vec<(String, String)>,
}

impl Redactor {
    /// A redactor of `secrets`. A multi-line value, such as a PEM key, is
    /// matched line by line, because output is redacted one line at a time.
    pub fn new(secrets: &[TaskSecret]) -> Self {
        let mut patterns: Vec<(String, String)> = secrets
            .iter()
            .flat_map(|secret| {
                let replacement = format!("[secret {}]", secret.name);
                secret
                    .value
                    .lines()
                    .map(|line| line.trim_end_matches('\r'))
                    .filter(|line| line.trim().chars().count() >= MIN_REDACTED_CHARS)
                    .map(move |line| (line.to_owned(), replacement.clone()))
            })
            .collect();
        Self::from_patterns(std::mem::take(&mut patterns))
    }

    /// A redactor of named values besides the task's secrets, such as the
    /// agent's token.
    pub fn of_values<'a>(values: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        Self::default().with_values(values)
    }

    /// This redactor, also replacing `values`.
    #[must_use]
    pub fn with_values<'a>(mut self, values: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        for (name, value) in values {
            self.patterns.extend(
                value
                    .lines()
                    .map(|line| line.trim_end_matches('\r'))
                    .filter(|line| line.trim().chars().count() >= MIN_REDACTED_CHARS)
                    .map(|line| (line.to_owned(), format!("[secret {name}]"))),
            );
        }
        Self::from_patterns(self.patterns)
    }

    fn from_patterns(mut patterns: Vec<(String, String)>) -> Self {
        patterns.sort_by(|left, right| {
            right
                .0
                .len()
                .cmp(&left.0.len())
                .then_with(|| left.0.cmp(&right.0))
        });
        patterns.dedup_by(|left, right| left.0 == right.0);
        Self { patterns }
    }

    /// Whether it replaces nothing.
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// `text` with every value replaced.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut text = Cow::Borrowed(text);
        for (value, replacement) in &self.patterns {
            if text.contains(value.as_str()) {
                text = Cow::Owned(text.replace(value.as_str(), replacement));
            }
        }
        text
    }
}

impl fmt::Debug for Redactor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Redactor")
            .field("patterns", &self.patterns.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ProjectId, SecretName, SecretScope};
    use uuid::Uuid;

    use super::*;

    fn secret(name: &str, value: &str, exposure: SecretExposure) -> TaskSecret {
        TaskSecret {
            name: SecretName::new(name).unwrap(),
            value: value.to_owned(),
            exposure,
            scope: SecretScope::Project(ProjectId(Uuid::nil())),
        }
    }

    fn secrets() -> TaskSecrets {
        TaskSecrets::new(vec![
            secret("DB_URL", "postgres://u:pw@db/test", SecretExposure::Checks),
            secret("API_KEY", "sk-test-123", SecretExposure::Harness),
        ])
    }

    #[test]
    fn checks_see_every_secret_and_the_harness_only_its_own() {
        let secrets = secrets();
        assert_eq!(
            secrets.checks_env(),
            [
                ("DB_URL".to_owned(), "postgres://u:pw@db/test".to_owned()),
                ("API_KEY".to_owned(), "sk-test-123".to_owned()),
            ]
        );
        assert_eq!(
            secrets.harness_env(),
            [("API_KEY".to_owned(), "sk-test-123".to_owned())]
        );
    }

    #[test]
    fn values_are_replaced_by_their_name() {
        let redactor = secrets().redactor();
        assert_eq!(
            redactor.redact("connecting to postgres://u:pw@db/test with sk-test-123"),
            "connecting to [secret DB_URL] with [secret API_KEY]"
        );
        assert!(matches!(redactor.redact("nothing here"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_multi_line_value_is_matched_line_by_line() {
        let key = "-----BEGIN KEY-----\r\nMIIBOgIBAAJBAK\nabc\n-----END KEY-----\n";
        let redactor = Redactor::new(&[secret("PEM", key, SecretExposure::Checks)]);
        assert_eq!(redactor.redact("MIIBOgIBAAJBAK"), "[secret PEM]");
        assert_eq!(
            redactor.redact("-----BEGIN KEY-----"),
            "[secret PEM]",
            "the carriage return is not part of the line"
        );
        assert_eq!(redactor.redact("abc"), "abc", "too short to redact");
    }

    #[test]
    fn the_longest_value_is_replaced_first() {
        let redactor = Redactor::new(&[
            secret("SHORT", "abcd", SecretExposure::Checks),
            secret("LONG", "abcdefgh", SecretExposure::Checks),
        ]);
        assert_eq!(
            redactor.redact("abcdefgh abcd"),
            "[secret LONG] [secret SHORT]"
        );
    }

    #[test]
    fn debug_output_shows_no_value() {
        let secrets = secrets();
        for shown in [format!("{secrets:?}"), format!("{:?}", secrets.redactor())] {
            assert!(!shown.contains("pw@db"), "{shown}");
            assert!(!shown.contains("sk-test"), "{shown}");
        }
    }
}
