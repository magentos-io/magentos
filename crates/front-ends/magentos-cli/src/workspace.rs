//! The files `magentos init` and `magentos agents enroll` keep in a working
//! copy: which Magentos resources it is bound to, the agent token, and the MCP
//! configuration a harness reads.
//!
//! `.magentos/project.json` and `.mcp.json` hold no secret and can be
//! committed. Tokens live only in `.env` and in the agent files of
//! `.magentos/agents/`, which are kept git-ignored with the runner's own
//! directories.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use magentos_contracts::{AgentId, ConnectionId, OrganizationId, ProjectId, RepositoryId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::error::CliError;

/// File, relative to the working copy, that names its Magentos resources.
pub(crate) const PROJECT_FILE: &str = ".magentos/project.json";
/// Variable of `.env` that carries the agent token.
pub(crate) const TOKEN_VARIABLE: &str = "MAGENTOS_TOKEN";
/// Directory, relative to the working copy, of one credentials file per
/// enrolled agent: the agents `magentos run` can start.
pub(crate) const AGENTS_DIR: &str = ".magentos/agents";
/// Directories of the working copy that hold secrets or runner state, never
/// to be committed.
pub(crate) const IGNORED_DIRS: [&str; 3] = [
    ".magentos/agents/",
    ".magentos/runs/",
    ".magentos/worktrees/",
];

/// One enrolled agent and its token, as `magentos run` reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgentFile {
    /// API the agent belongs to.
    pub(crate) api_url: Url,
    /// The agent, so a runner can recognise the leases it holds.
    pub(crate) agent_id: AgentId,
    /// Its name, also the file's name.
    pub(crate) name: String,
    /// Program that drives its model, which selects the runner's harness.
    pub(crate) harness: Option<String>,
    /// Model the harness runs.
    pub(crate) model: Option<String>,
    /// The agent token.
    pub(crate) token: String,
    /// When the token stops working, as RFC 3339; absent when it never expires.
    pub(crate) token_expires_at: Option<String>,
}

impl AgentFile {
    /// Where the file of agent `name` lives in `dir`, or `None` when the name
    /// is not a safe file name.
    pub(crate) fn path(dir: &Path, name: &str) -> Option<PathBuf> {
        is_file_name(name).then(|| dir.join(AGENTS_DIR).join(format!("{name}.env")))
    }

    /// Writes the file, readable by its owner only, and returns its path.
    pub(crate) fn write(&self, dir: &Path) -> Result<PathBuf, CliError> {
        let path = Self::path(dir, &self.name)
            .ok_or_else(|| CliError::Context(format!("{:?} cannot name a file", self.name)))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut contents = String::new();
        for (name, value) in self.variables() {
            if let Some(value) = value {
                contents.push_str(&format!("{name}={value}\n"));
            }
        }
        write_private(&path, &contents)?;
        Ok(path)
    }

    fn variables(&self) -> [(&'static str, Option<String>); 7] {
        [
            (
                "MAGENTOS_API_URL",
                Some(self.api_url.as_str().trim_end_matches('/').to_owned()),
            ),
            ("MAGENTOS_AGENT_ID", Some(self.agent_id.0.to_string())),
            ("MAGENTOS_AGENT_NAME", Some(self.name.clone())),
            ("MAGENTOS_AGENT_HARNESS", self.harness.clone()),
            ("MAGENTOS_AGENT_MODEL", self.model.clone()),
            (TOKEN_VARIABLE, Some(self.token.clone())),
            ("MAGENTOS_TOKEN_EXPIRES_AT", self.token_expires_at.clone()),
        ]
    }
}

/// Whether `name` can be a file name on every platform without escaping:
/// letters, digits, `.`, `_`, and `-`, not starting with `.`.
pub(crate) fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._-".contains(character))
}

/// The Magentos resources a working copy is bound to.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct ProjectFile {
    /// API the resources live in.
    pub(crate) api_url: Url,
    /// Organisation that owns the project and the connection.
    pub(crate) organization_id: OrganizationId,
    /// Project agents of this working copy enrol in.
    pub(crate) project_id: ProjectId,
    /// Repository tasks of this working copy start from.
    pub(crate) repository_id: RepositoryId,
    /// Git connection the repository is reached through.
    pub(crate) connection_id: ConnectionId,
}

impl ProjectFile {
    /// Reads the project file of `dir`, if `magentos init` wrote one.
    pub(crate) fn read(dir: &Path) -> Result<Option<Self>, CliError> {
        let path = dir.join(PROJECT_FILE);
        match fs::read(&path) {
            Ok(contents) => serde_json::from_slice(&contents).map(Some).map_err(|_| {
                CliError::Context(format!(
                    "{} is invalid; run `magentos init` again",
                    path.display()
                ))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes the project file of `dir` and returns its path.
    pub(crate) fn write(&self, dir: &Path) -> Result<PathBuf, CliError> {
        let path = dir.join(PROJECT_FILE);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, format!("{}\n", serde_json::to_string_pretty(self)?))?;
        Ok(path)
    }
}

/// Sets `name=value` in the dotenv file `path`, keeping its other lines.
///
/// The file carries a token, so on Unix only its owner may read it: it is
/// created with mode 0600, and an existing one is narrowed to 0600 before
/// the value is written.
pub(crate) fn set_env_variable(path: &Path, name: &str, value: &str) -> Result<(), CliError> {
    let existing = read_optional(path)?;
    write_private(path, &with_env_variable(&existing, name, value))
}

#[cfg(unix)]
fn write_private(path: &Path, contents: &str) -> Result<(), CliError> {
    use std::{
        fs::{OpenOptions, Permissions},
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };

    if path.exists() {
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

/// Windows files inherit the access list of their directory, which a user
/// profile already limits to its owner.
#[cfg(not(unix))]
fn write_private(path: &Path, contents: &str) -> Result<(), CliError> {
    fs::write(path, contents)?;
    Ok(())
}

fn with_env_variable(existing: &str, name: &str, value: &str) -> String {
    let assignment = format!("{name}={value}");
    let is_assignment = |line: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim() == name)
    };
    let mut replaced = false;
    let mut lines: Vec<String> = existing
        .lines()
        .filter_map(|line| {
            if !is_assignment(line) {
                return Some(line.to_owned());
            }
            // The first assignment takes the new value; later ones would
            // override it, so they go.
            (!std::mem::replace(&mut replaced, true)).then(|| assignment.clone())
        })
        .collect();
    if !replaced {
        lines.push(assignment);
    }
    let mut contents = lines.join("\n");
    contents.push('\n');
    contents
}

/// Adds `entry` to the `.gitignore` of `dir` unless a line already names it.
///
/// Returns whether the file changed. A negated or wider pattern is not
/// interpreted; the caller only needs to know the entry is listed.
pub(crate) fn ensure_git_ignored(dir: &Path, entry: &str) -> Result<bool, CliError> {
    let path = dir.join(".gitignore");
    let existing = read_optional(&path)?;
    if existing
        .lines()
        .any(|line| line.trim().trim_start_matches('/') == entry)
    {
        return Ok(false);
    }
    let mut contents = existing;
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents.push_str(entry);
    contents.push('\n');
    fs::write(path, contents)?;
    Ok(true)
}

/// The value `name` is assigned in the dotenv file at `path`, if any: the
/// first assignment, as [`set_env_variable`] writes it, without quotes.
pub(crate) fn env_variable(path: &Path, name: &str) -> Result<Option<String>, CliError> {
    Ok(read_optional(path)?.lines().find_map(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| {
            let value = value.trim();
            value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(value)
                .to_owned()
        })
    }))
}

/// Points remote `name` of the working copy `dir` at `url`, the Git proxy's
/// remote of the repository, and, with `helper`, makes Git ask `helper` for
/// the token whenever it talks to the API's origin. Nothing secret is written:
/// the helper reads the token when Git runs.
///
/// Returns `false`, changing nothing, when `dir` is not a Git working copy.
pub(crate) fn configure_git_remote(
    dir: &Path,
    name: &str,
    url: &Url,
    helper: Option<&str>,
) -> Result<bool, CliError> {
    if git_in(dir, &["rev-parse", "--git-dir"]).is_err() {
        return Ok(false);
    }
    let verb = if git_in(dir, &["remote", "get-url", name]).is_ok() {
        "set-url"
    } else {
        "add"
    };
    git_in(dir, &["remote", verb, name, url.as_str()])?;
    if let Some(helper) = helper {
        let key = format!("credential.{}.helper", url.origin().ascii_serialization());
        // An empty helper first clears those configured globally, such as a
        // desktop credential manager that would prompt for the API.
        git_in(dir, &["config", "--replace-all", &key, ""])?;
        git_in(dir, &["config", "--add", &key, helper])?;
    }
    Ok(true)
}

fn git_in(dir: &Path, args: &[&str]) -> Result<String, CliError> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    Err(CliError::Context(format!(
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// Whether Git tracks `file` in the working copy `dir`. A directory outside
/// Git, or no Git at all, tracks nothing.
pub(crate) fn is_tracked(dir: &Path, file: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["ls-files", "--error-unmatch", "--", file])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Writes the `magentos` server into the `.mcp.json` of `dir`, keeping the
/// other servers. The token is referenced, never written.
pub(crate) fn write_mcp_config(dir: &Path, api_url: &Url) -> Result<PathBuf, CliError> {
    let path = dir.join(".mcp.json");
    let existing = read_optional(&path)?;
    let config = with_magentos_server(&existing, api_url).map_err(|_| {
        CliError::Context(format!(
            "{} is not a JSON object; fix or remove it",
            path.display()
        ))
    })?;
    fs::write(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&config)?),
    )?;
    Ok(path)
}

fn with_magentos_server(existing: &str, api_url: &Url) -> Result<Value, ()> {
    let mut config = if existing.trim().is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Value>(existing) {
            Ok(Value::Object(config)) => config,
            _ => return Err(()),
        }
    };
    let servers = config
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else {
        return Err(());
    };
    servers.insert(
        "magentos".to_owned(),
        json!({
            "type": "stdio",
            "command": "magentos-mcp",
            "args": [],
            "env": {
                "MAGENTOS_API_URL": api_url.as_str().trim_end_matches('/'),
                TOKEN_VARIABLE: format!("${{{TOKEN_VARIABLE}}}"),
            },
        }),
    );
    Ok(Value::Object(config))
}

fn read_optional(path: &Path) -> Result<String, CliError> {
    match fs::read_to_string(path) {
        Ok(contents) => Ok(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("magentos-cli-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_token_replaces_the_previous_one_and_keeps_other_variables() {
        let existing = "# local\nOTHER=1\nMAGENTOS_TOKEN=old\nexport MAGENTOS_TOKEN=older\n";

        assert_eq!(
            with_env_variable(existing, TOKEN_VARIABLE, "mag_new"),
            "# local\nOTHER=1\nMAGENTOS_TOKEN=mag_new\n"
        );
        assert_eq!(
            with_env_variable("", TOKEN_VARIABLE, "mag_new"),
            "MAGENTOS_TOKEN=mag_new\n"
        );
        assert_eq!(
            with_env_variable("MAGENTOS_TOKEN_OLD=x", TOKEN_VARIABLE, "t"),
            "MAGENTOS_TOKEN_OLD=x\nMAGENTOS_TOKEN=t\n"
        );
    }

    #[test]
    fn a_dotenv_variable_is_read_back_without_quotes() {
        let dir = dir();
        let path = dir.join(".env");
        fs::write(
            &path,
            "# x\nOTHER=1\nexport MAGENTOS_TOKEN=\"mag_a\"\nMAGENTOS_TOKEN=mag_b\n",
        )
        .unwrap();

        assert_eq!(
            env_variable(&path, TOKEN_VARIABLE).unwrap().as_deref(),
            Some("mag_a")
        );
        assert_eq!(env_variable(&path, "MISSING").unwrap(), None);
        assert_eq!(
            env_variable(&dir.join("none"), TOKEN_VARIABLE).unwrap(),
            None
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_proxy_remote_is_configured_without_a_secret() {
        let dir = dir();
        let url: Url = "http://127.0.0.1:8080/git/00000000-0000-0000-0000-000000000000.git"
            .parse()
            .unwrap();
        assert!(!configure_git_remote(&dir, "magentos", &url, None).unwrap());
        git_in(&dir, &["init", "--quiet"]).unwrap();

        for _ in 0..2 {
            assert!(
                configure_git_remote(&dir, "magentos", &url, Some("!magentos git-credential"))
                    .unwrap()
            );
        }

        assert_eq!(
            git_in(&dir, &["remote", "get-url", "magentos"]).unwrap(),
            url.as_str()
        );
        let helpers = git_in(
            &dir,
            &[
                "config",
                "--null",
                "--get-all",
                "credential.http://127.0.0.1:8080.helper",
            ],
        )
        .unwrap();
        // The global helpers cleared, then this one: running it twice does
        // not stack helpers.
        assert_eq!(helpers, "\0!magentos git-credential\0");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_dotenv_file_is_ignored_once() {
        let dir = dir();
        fs::write(dir.join(".gitignore"), "target").unwrap();

        assert!(ensure_git_ignored(&dir, ".env").unwrap());
        assert!(!ensure_git_ignored(&dir, ".env").unwrap());
        assert_eq!(
            fs::read_to_string(dir.join(".gitignore")).unwrap(),
            "target\n.env\n"
        );
        fs::write(dir.join(".gitignore"), "/.env\n").unwrap();
        assert!(!ensure_git_ignored(&dir, ".env").unwrap());
    }

    #[test]
    fn a_file_outside_git_is_not_tracked() {
        let dir = dir();
        fs::write(
            dir.join(".env"),
            "X=1
",
        )
        .unwrap();

        assert!(!is_tracked(&dir, ".env"));
    }

    #[test]
    fn the_mcp_config_names_the_token_and_keeps_other_servers() {
        let url: Url = "http://localhost:8080/".parse().unwrap();
        let config =
            with_magentos_server(r#"{"mcpServers":{"other":{"command":"x"}}}"#, &url).unwrap();

        assert_eq!(config["mcpServers"]["other"]["command"], "x");
        let env = &config["mcpServers"]["magentos"]["env"];
        assert_eq!(env["MAGENTOS_TOKEN"], "${MAGENTOS_TOKEN}");
        assert_eq!(env["MAGENTOS_API_URL"], "http://localhost:8080");
        assert!(with_magentos_server("[1]", &url).is_err());
        assert!(with_magentos_server(r#"{"mcpServers":[]}"#, &url).is_err());
    }

    #[test]
    fn an_agent_file_is_private_and_skips_absent_values() {
        let dir = dir();
        let file = AgentFile {
            api_url: "http://localhost:8080/".parse().unwrap(),
            agent_id: AgentId(uuid::Uuid::nil()),
            name: "claude-1".to_owned(),
            harness: Some("claude-code".to_owned()),
            model: None,
            token: "mag_x".to_owned(),
            token_expires_at: None,
        };

        let path = file.write(&dir).unwrap();

        assert_eq!(path, dir.join(".magentos/agents/claude-1.env"));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "MAGENTOS_API_URL=http://localhost:8080\n\
             MAGENTOS_AGENT_ID=00000000-0000-0000-0000-000000000000\n\
             MAGENTOS_AGENT_NAME=claude-1\n\
             MAGENTOS_AGENT_HARNESS=claude-code\n\
             MAGENTOS_TOKEN=mag_x\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn only_plain_names_make_agent_files() {
        for name in ["claude-1", "qwen3.coder_30b"] {
            assert!(is_file_name(name), "{name}");
        }
        for name in ["", ".hidden", "a/b", "a b", "..", "é"] {
            assert!(!is_file_name(name), "{name}");
        }
        assert_eq!(AgentFile::path(Path::new("."), "a/b"), None);
    }

    #[test]
    fn the_project_file_round_trips() {
        let dir = dir();
        let nil = uuid::Uuid::nil();
        let file = ProjectFile {
            api_url: "http://localhost:8080".parse().unwrap(),
            organization_id: OrganizationId(nil),
            project_id: ProjectId(nil),
            repository_id: RepositoryId(nil),
            connection_id: ConnectionId(nil),
        };

        assert_eq!(ProjectFile::read(&dir).unwrap(), None);
        file.write(&dir).unwrap();
        assert_eq!(ProjectFile::read(&dir).unwrap(), Some(file));
    }
}
