//! How the proxy starts Git: with a clean environment, so neither the API's
//! secrets nor the server's credential helpers reach Git or the hook.

use std::{ffi::OsStr, path::Path, process::Stdio};

use magentos_providers::GitHttpAuthorization;
use tokio::process::Command;

/// Variables a Git process keeps from the API's environment: enough to find
/// programs, a temporary directory, and the system's certificates.
const KEPT_VARIABLES: [&str; 11] = [
    "PATH",
    "SYSTEMROOT",
    "SystemRoot",
    "TEMP",
    "TMP",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "GIT_EXEC_PATH",
];

/// A `git` command with a clean environment, no prompts, no global config, and
/// no credential helper. It is killed if dropped before it ends.
pub(crate) fn git(mirror_dir: &Path) -> Command {
    let mut command = Command::new("git");
    command.env_clear();
    for name in KEPT_VARIABLES {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        // A missing file is an empty config, so the server user's own
        // `~/.gitconfig` never applies.
        .env("GIT_CONFIG_GLOBAL", mirror_dir.join(".no-global-config"))
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "credential.helper=", "-c", "core.askPass="])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

/// Lets Git authenticate to the host with `authorization`, through the
/// environment: a header in a command line or a config file could be read by
/// other users or left on disk. Child processes, such as the mirror's hook,
/// inherit it.
pub(crate) fn authorize(command: &mut Command, authorization: &GitHttpAuthorization) {
    command
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "http.extraHeader")
        .env(
            "GIT_CONFIG_VALUE_0",
            format!("Authorization: {}", authorization.expose()),
        );
}

/// Runs a short Git command to its end and returns its standard output, or
/// its standard error as the failure.
pub(crate) async fn run<I, S>(mut command: Command, args: I) -> Result<Vec<u8>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|error| format!("cannot run git: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}
