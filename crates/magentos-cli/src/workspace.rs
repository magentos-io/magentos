//! The files `magentos init` and `magentos agents enroll` keep in a working
//! copy: which Magentos resources it is bound to, the agent token, and the MCP
//! configuration a harness reads.
//!
//! `.magentos/project.json` and `.mcp.json` hold no secret and can be
//! committed. The token lives only in `.env`, which is kept git-ignored.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use magentos_contracts::{ConnectionId, OrganizationId, ProjectId, RepositoryId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::error::CliError;

/// File, relative to the working copy, that names its Magentos resources.
pub(crate) const PROJECT_FILE: &str = ".magentos/project.json";
/// Variable of `.env` that carries the agent token.
pub(crate) const TOKEN_VARIABLE: &str = "MAGENTOS_TOKEN";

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

/// The idempotency key a setup step creates `what` under, the same on every
/// run: two runs racing on one resource create it once.
pub(crate) fn derived_key(operation: &str, parts: &[&str]) -> String {
    let mut key = format!("{operation}:{}", parts.join(":"));
    // Keys are capped at 255 bytes; names are at most 200 characters, so this
    // only trims pathological input, on a character boundary.
    while key.len() > 255 {
        key.pop();
    }
    key
}

/// Reads a lifetime such as `8h`, `30m`, `2d`, or `3600` (seconds).
pub(crate) fn parse_lifetime(text: &str) -> Result<u32, String> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last() {
        Some((index, unit)) if unit.is_ascii_alphabetic() => (&text[..index], unit),
        _ => (text, 's'),
    };
    let factor = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return Err(format!("unknown unit {unit:?}; use s, m, h, or d")),
    };
    let number: u32 = number
        .parse()
        .map_err(|_| format!("{text:?} is not a lifetime such as 8h, 30m, or 3600"))?;
    match number.checked_mul(factor) {
        Some(0) => Err("a token lifetime must be longer than zero".to_owned()),
        Some(seconds) => Ok(seconds),
        None => Err(format!("{text:?} is too long")),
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

    #[test]
    fn a_lifetime_reads_units_and_refuses_zero() {
        assert_eq!(parse_lifetime("8h"), Ok(8 * 3600));
        assert_eq!(parse_lifetime("30m"), Ok(1800));
        assert_eq!(parse_lifetime("2d"), Ok(172_800));
        assert_eq!(parse_lifetime("3600"), Ok(3600));
        assert!(parse_lifetime("0h").is_err());
        assert!(parse_lifetime("8w").is_err());
        assert!(parse_lifetime("h").is_err());
        assert!(parse_lifetime("99999999d").is_err());
    }

    #[test]
    fn a_derived_key_is_stable_and_bounded() {
        assert_eq!(
            derived_key("init-project", &["org", "app"]),
            derived_key("init-project", &["org", "app"])
        );
        assert!(derived_key("x", &[&"é".repeat(300)]).len() <= 255);
    }
}
