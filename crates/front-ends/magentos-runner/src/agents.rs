//! The agents a runner can start: one credentials file per agent in
//! `.magentos/agents/`, written by `magentos agents enroll`.
//!
//! The runner reads a file again before every claim, so enrolling an agent
//! again gives a running session its new token.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{DateTime, Utc};
use magentos_contracts::{AGENT_TOKEN_MARKER, AgentId};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

/// Directory of the agent files, relative to the working copy.
pub const AGENTS_DIR: &str = ".magentos/agents";

/// One enrolled agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentCredentials {
    /// The file it was read from.
    pub file: PathBuf,
    /// API the agent belongs to.
    pub api_url: Url,
    /// The agent.
    pub agent_id: AgentId,
    /// Its name.
    pub name: String,
    /// The harness it runs, which selects the runner's harness configuration.
    pub harness: Option<String>,
    /// The model its harness runs.
    pub model: Option<String>,
    /// Its token.
    pub token: String,
    /// When the token stops working; `None` when it never expires.
    pub token_expires_at: Option<DateTime<Utc>>,
}

/// Why an agent file cannot be used.
#[derive(Debug, Error)]
pub enum AgentFileError {
    /// The file or directory could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// What was read.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
    /// The file lacks a variable or holds a bad value.
    #[error("{path}: {message}; run `magentos agents enroll` again")]
    Invalid {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
}

impl AgentCredentials {
    /// Reads one agent file.
    pub fn read(path: &Path) -> Result<Self, AgentFileError> {
        let text = fs::read_to_string(path).map_err(|source| AgentFileError::Read {
            path: path.to_owned(),
            source,
        })?;
        let invalid = |message: String| AgentFileError::Invalid {
            path: path.to_owned(),
            message,
        };
        let variables = parse_env(&text);
        let required = |name: &str| {
            variables
                .get(name)
                .filter(|value| !value.is_empty())
                .cloned()
                .ok_or_else(|| invalid(format!("{name} is missing")))
        };
        let token = required("MAGENTOS_TOKEN")?;
        if !token.starts_with(AGENT_TOKEN_MARKER) {
            return Err(invalid(format!(
                "MAGENTOS_TOKEN is not an agent token ({AGENT_TOKEN_MARKER}...)"
            )));
        }
        let api_url = required("MAGENTOS_API_URL")?;
        let api_url = Url::parse(&format!("{}/", api_url.trim_end_matches('/')))
            .map_err(|_| invalid("MAGENTOS_API_URL is not a URL".to_owned()))?;
        let agent_id = Uuid::parse_str(&required("MAGENTOS_AGENT_ID")?)
            .map_err(|_| invalid("MAGENTOS_AGENT_ID is not a UUID".to_owned()))?;
        let token_expires_at = variables
            .get("MAGENTOS_TOKEN_EXPIRES_AT")
            .filter(|value| !value.is_empty())
            .map(|value| {
                DateTime::parse_from_rfc3339(value)
                    .map(|at| at.with_timezone(&Utc))
                    .map_err(|_| invalid("MAGENTOS_TOKEN_EXPIRES_AT is not a date".to_owned()))
            })
            .transpose()?;
        Ok(Self {
            file: path.to_owned(),
            api_url,
            agent_id: AgentId(agent_id),
            name: required("MAGENTOS_AGENT_NAME")?,
            harness: variables.get("MAGENTOS_AGENT_HARNESS").cloned(),
            model: variables.get("MAGENTOS_AGENT_MODEL").cloned(),
            token,
            token_expires_at,
        })
    }

    /// Reads every agent file of the working copy at `root`, by name.
    pub fn read_all(root: &Path) -> Result<Vec<Self>, AgentFileError> {
        Self::read_dir(&root.join(AGENTS_DIR))
    }

    /// Reads every agent file (`*.env`) of `dir`, by name.
    pub fn read_dir(dir: &Path) -> Result<Vec<Self>, AgentFileError> {
        let dir = dir.to_path_buf();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(AgentFileError::Read { path: dir, source }),
        };
        let mut agents = Vec::new();
        for entry in entries {
            let path = entry
                .map_err(|source| AgentFileError::Read {
                    path: dir.clone(),
                    source,
                })?
                .path();
            if path.extension().is_some_and(|extension| extension == "env") {
                agents.push(Self::read(&path)?);
            }
        }
        agents.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(agents)
    }

    /// Whether the token stops working within `span` of `now`.
    pub fn expires_within(&self, now: DateTime<Utc>, span: Duration) -> bool {
        let span = chrono::Duration::from_std(span).unwrap_or(chrono::Duration::MAX);
        self.token_expires_at
            .is_some_and(|expires_at| expires_at <= now + span)
    }
}

/// Reads `NAME=value` lines; blank lines and `#` comments are skipped, and a
/// leading `export` and surrounding quotes are dropped.
fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let (name, value) = line.split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or(value);
            Some((name.trim().to_owned(), value.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `magentos agents enroll` writes.
    const FILE: &str = "MAGENTOS_API_URL=http://localhost:8080\n\
        MAGENTOS_AGENT_ID=00000000-0000-0000-0000-000000000007\n\
        MAGENTOS_AGENT_NAME=claude-1\n\
        MAGENTOS_AGENT_HARNESS=claude-code\n\
        MAGENTOS_TOKEN=mag_secret\n\
        MAGENTOS_TOKEN_EXPIRES_AT=2026-11-18T20:00:00+00:00\n";

    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("magentos-agents-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join(AGENTS_DIR)).unwrap();
        root
    }

    #[test]
    fn the_enrolled_files_are_read_by_name() {
        let root = root();
        fs::write(
            root.join(AGENTS_DIR).join("claude-2.env"),
            FILE.replace("claude-1", "claude-2"),
        )
        .unwrap();
        fs::write(root.join(AGENTS_DIR).join("claude-1.env"), FILE).unwrap();
        fs::write(root.join(AGENTS_DIR).join("notes.txt"), "x").unwrap();

        let agents = AgentCredentials::read_all(&root).unwrap();

        assert_eq!(agents.len(), 2);
        let agent = &agents[0];
        assert_eq!(agent.name, "claude-1");
        assert_eq!(agent.api_url.as_str(), "http://localhost:8080/");
        assert_eq!(agent.harness.as_deref(), Some("claude-code"));
        assert_eq!(agent.model, None);
        assert_eq!(agent.token, "mag_secret");
        let expiry: DateTime<Utc> = "2026-11-18T20:00:00Z".parse().unwrap();
        assert_eq!(agent.token_expires_at, Some(expiry));
        let hour = Duration::from_secs(3600);
        assert!(agent.expires_within(expiry - chrono::Duration::minutes(30), hour));
        assert!(!agent.expires_within(expiry - chrono::Duration::hours(2), hour));
    }

    #[test]
    fn no_directory_means_no_agents_and_a_bad_file_is_refused() {
        let empty = std::env::temp_dir().join(format!("magentos-none-{}", Uuid::new_v4()));
        assert_eq!(AgentCredentials::read_all(&empty).unwrap(), Vec::new());

        let root = root();
        let path = root.join(AGENTS_DIR).join("x.env");
        for bad in [
            FILE.replace("mag_secret", "operator-token"),
            FILE.replace("MAGENTOS_AGENT_ID=", "IGNORED="),
            FILE.replace("2026-11-18T20:00:00+00:00", "tomorrow"),
        ] {
            fs::write(&path, bad).unwrap();
            assert!(AgentCredentials::read(&path).is_err());
        }
    }

    #[test]
    fn dotenv_lines_are_read_leniently() {
        let variables = parse_env("# comment\n\nexport A=\"1\"\nB = two\nnot a variable\n");

        assert_eq!(variables["A"], "1");
        assert_eq!(variables["B"], "two");
        assert_eq!(variables.len(), 2);
    }
}
