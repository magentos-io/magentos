//! Command-line interface for the Magentos control plane.

mod client;
mod commands;
mod credentials;
mod error;
mod workspace;

use clap::Parser;
use clap::ValueEnum;
use url::Url;

pub use error::CliError;

/// Top-level Magentos CLI configuration and command dispatch.
#[derive(Parser)]
#[command(name = "magentos", about = "Magentos development control plane CLI")]
pub struct Cli {
    /// Base URL for the Magentos HTTP API.
    #[arg(
        long,
        env = "MAGENTOS_API_URL",
        default_value = "http://localhost:8080"
    )]
    api_url: Url,
    /// API version used to construct command endpoints.
    #[arg(long, env = "MAGENTOS_API_VERSION", default_value = "v1")]
    api_version: ApiVersion,
    /// Bearer token: an agent token (`mag_...`), or the operator token. Without
    /// one, the credential `magentos login` kept is used. Prefer the
    /// environment variable, which keeps it out of shell history.
    #[arg(long, env = "MAGENTOS_TOKEN", hide_env_values = true)]
    token: Option<String>,
    #[command(subcommand)]
    command: commands::Command,
}

impl Cli {
    /// Dispatches a parsed CLI command through the versioned command hierarchy.
    pub async fn run(self) -> Result<(), CliError> {
        let dir = std::env::current_dir()?;
        let token = self.token.filter(|token| !token.trim().is_empty());
        let connection = |token| commands::auth::Connection {
            api_url: &self.api_url,
            api_version: self.api_version,
            token,
            dir: &dir,
        };
        let command = match self.command {
            commands::Command::Login(args) => {
                return commands::auth::login(args, connection(token)).await;
            }
            commands::Command::Logout(args) => {
                return commands::auth::logout(args, connection(token)).await;
            }
            commands::Command::Auth(commands::auth::AuthCommand::Status) => {
                return commands::auth::status(connection(token)).await;
            }
            command => command,
        };
        let resolved = if command.uses_kept_credential() {
            credentials::resolve(&self.api_url, token, &dir).await?
        } else {
            credentials::Resolved {
                token,
                session: None,
            }
        };
        let client = client::ApiClient::new(
            self.api_url,
            self.api_version,
            resolved.token,
            resolved.session,
        )?;
        command.run(&client).await
    }
}

/// Supported public API versions.
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum ApiVersion {
    /// Version 1 of the Magentos HTTP API.
    #[default]
    V1,
}

impl ApiVersion {
    pub(crate) fn path_prefix(self) -> &'static str {
        match self {
            Self::V1 => "v1",
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::Cli;

    #[test]
    fn parses_tag_commands() {
        let id = "00000000-0000-0000-0000-000000000000";

        for args in [
            vec!["tags", "set", "task", id, "team=payments"],
            vec!["tags", "set", "repo", id, "urgent"],
            vec!["tags", "remove", "project", id, "team"],
            vec!["tags", "list", "repository", id],
            vec!["get", "tasks", "--tag", "team=payments"],
        ] {
            let command = std::iter::once("magentos").chain(args.iter().copied());
            assert!(Cli::try_parse_from(command).is_ok(), "{args:?}");
        }
        assert!(Cli::try_parse_from(["magentos", "tags", "list", "group", id]).is_err());
    }

    #[test]
    fn parses_setup_and_task_edit_commands() {
        let id = "00000000-0000-0000-0000-000000000000";
        let parses = |args: &[&str]| {
            Cli::try_parse_from(std::iter::once("magentos").chain(args.iter().copied())).is_ok()
        };

        assert!(parses(&["init", "--github", "acme/app"]));
        assert!(parses(&[
            "init",
            "--github",
            "acme/app",
            "--org",
            "Acme",
            "--connection-id",
            id
        ]));
        assert!(!parses(&["init", "--github", "acme"]));
        assert!(parses(&["agents", "enroll", "claude-1"]));
        assert!(parses(&[
            "agents",
            "enroll",
            "claude-1",
            "--project-id",
            id,
            "--ttl",
            "30m"
        ]));
        assert!(!parses(&["agents", "enroll", "claude-1", "--ttl", "0h"]));
        assert!(parses(&["agents", "enroll", "claude", "--count", "3"]));
        assert!(parses(&[
            "agents",
            "enroll",
            "claude",
            "--repository-id",
            id
        ]));
        assert!(parses(&["git-credential", "get"]));
        assert!(!parses(&["agents", "enroll", "claude", "--count", "0"]));
        assert!(parses(&[
            "tasks",
            "update",
            "--task-id",
            id,
            "--priority",
            "-5"
        ]));
        assert!(parses(&[
            "tasks",
            "create",
            "--repository-id",
            id,
            "--title",
            "t",
            "--base-sha",
            "a",
            "--description-file",
            "-"
        ]));
        // One description source at a time.
        assert!(!parses(&[
            "tasks",
            "update",
            "--task-id",
            id,
            "--description",
            "x",
            "--description-file",
            "f"
        ]));
    }

    #[test]
    fn parses_repository_connection_commands() {
        let id = "00000000-0000-0000-0000-000000000000";
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                [
                    "magentos",
                    "repositories",
                    "set-connection",
                    "--repository-id",
                    id,
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )
        };

        assert!(parse(&["--connection-id", id]).is_ok());
        assert!(parse(&["--detach", "--idempotency-key", "retry-1"]).is_ok());
        // Exactly one of a connection or `--detach`.
        assert!(parse(&[]).is_err());
        assert!(parse(&["--connection-id", id, "--detach"]).is_err());
    }

    #[test]
    fn parses_change_commands() {
        let id = "00000000-0000-0000-0000-000000000000";
        let sha = "b".repeat(40);

        for args in [
            vec![
                "changes",
                "propose",
                "--task-id",
                id,
                "--lease-epoch",
                "1",
                "--result-sha",
                &sha,
                "--branch",
                "magentos/task-1",
            ],
            vec![
                "changes",
                "propose",
                "--task-id",
                id,
                "--lease-epoch",
                "2",
                "--result-sha",
                &sha,
                "--branch",
                "magentos/task-1",
                "--idempotency-key",
                "retry-1",
            ],
            vec!["changes", "get", "--change-id", id],
            vec!["changes", "list", "--task-id", id],
        ] {
            let command = std::iter::once("magentos").chain(args.iter().copied());
            assert!(Cli::try_parse_from(command).is_ok(), "{args:?}");
        }
        // Every field that identifies the proposal is required, and ids are UUIDs.
        assert!(Cli::try_parse_from(["magentos", "changes", "propose", "--task-id", id,]).is_err());
        assert!(Cli::try_parse_from(["magentos", "changes", "get", "--change-id", "x"]).is_err()); // The proposer comes from the token, so the flag no longer exists.
        assert!(
            Cli::try_parse_from([
                "magentos",
                "tasks",
                "claim",
                "--task-id",
                id,
                "--agent-id",
                id,
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_agent_commands_and_the_global_token() {
        let id = "00000000-0000-0000-0000-000000000000";

        for args in [
            vec![
                "agents",
                "create",
                "--project-id",
                id,
                "--name",
                "claude-code",
            ],
            vec![
                "agents",
                "create",
                "--project-id",
                id,
                "--name",
                "local",
                "--harness",
                "opencode",
                "--model",
                "qwen3-coder-30b",
            ],
            vec!["agents", "update", "--agent-id", id, "--model", "m"],
            vec!["agents", "update", "--agent-id", id, "--clear-harness"],
            vec!["agents", "list", "--project-id", id],
            vec!["agents", "disable", "--agent-id", id],
            vec![
                "agents",
                "tokens",
                "issue",
                "--agent-id",
                id,
                "--expires-in-seconds",
                "3600",
            ],
            vec!["agents", "tokens", "list", "--agent-id", id],
            vec!["agents", "tokens", "revoke", "--token-id", id],
            vec!["--token", "mag_x", "tasks", "claim", "--task-id", id],
            vec!["--token", "mag_x", "tasks", "next"],
            vec!["tasks", "next", "--repository-id", id],
            vec![
                "tasks",
                "next",
                "--lease-seconds",
                "600",
                "--idempotency-key",
                "k",
            ],
            vec!["tags", "set", "agent", id, "requires.lang=rust"],
        ] {
            let command = std::iter::once("magentos").chain(args.iter().copied());
            assert!(Cli::try_parse_from(command).is_ok(), "{args:?}");
        }
    }

    #[test]
    fn an_agent_update_cannot_set_and_clear_the_same_field() {
        let id = "00000000-0000-0000-0000-000000000000";

        for extra in [
            ["--model", "m", "--clear-model"],
            ["--harness", "h", "--clear-harness"],
        ] {
            let args = ["magentos", "agents", "update", "--agent-id", id]
                .into_iter()
                .chain(extra);
            assert!(Cli::try_parse_from(args).is_err(), "{extra:?}");
        }
    }

    #[test]
    fn parses_log_commands() {
        let id = "00000000-0000-0000-0000-000000000000";

        for args in [
            vec!["logs", "list"],
            vec!["logs", "list", "--table", "tasks", "--change", "update"],
            vec![
                "logs",
                "list",
                "--actor",
                id,
                "--since",
                "2026-01-01T00:00:00Z",
            ],
            vec![
                "logs", "resource", "task", id, "--before", "9", "--limit", "5",
            ],
            vec!["logs", "resource", "repo", id, "--operation", "tasks.claim"],
            vec!["logs", "show", "42"],
            vec!["logs", "watch"],
            vec![
                "logs",
                "watch",
                "--table",
                "tasks",
                "--resource",
                id,
                "--after",
                "0",
                "--limit",
                "1",
            ],
        ] {
            let command = std::iter::once("magentos").chain(args.iter().copied());
            assert!(Cli::try_parse_from(command).is_ok(), "{args:?}");
        }
        assert!(Cli::try_parse_from(["magentos", "logs", "list", "--change", "nope"]).is_err());
        for invalid in [["--after", "-1"], ["--after", "abc"], ["--limit", "0"]] {
            let command = ["magentos", "logs", "watch"].into_iter().chain(invalid);
            assert!(Cli::try_parse_from(command).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn the_runner_exists_only_with_the_runner_feature() {
        let parsed = Cli::try_parse_from(["magentos", "run", "--agents", "3"]);
        assert_eq!(parsed.is_ok(), cfg!(feature = "runner"));
    }

    #[cfg(feature = "runner")]
    #[test]
    fn parses_run_commands() {
        for args in [
            vec!["magentos", "run"],
            vec!["magentos", "run", "--agents", "3", "--max-tasks", "1"],
            vec!["magentos", "run", "--agent", "a", "--agent", "b", "--check"],
            vec![
                "magentos",
                "run",
                "--config",
                "other.toml",
                "--dir",
                "/repo",
            ],
            vec![
                "magentos",
                "run",
                "--repository",
                "00000000-0000-0000-0000-000000000000",
            ],
            // The cache holds every repository, filter or not.
            vec!["magentos", "run", "--cache-dir", "/cache"],
        ] {
            assert!(Cli::try_parse_from(&args).is_ok(), "{args:?}");
        }
        for args in [
            vec!["magentos", "run", "--agents", "0"],
            vec!["magentos", "run", "--agents", "2", "--agent", "a"],
        ] {
            assert!(Cli::try_parse_from(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn the_console_exists_only_with_the_tui_feature() {
        let parsed = Cli::try_parse_from(["magentos", "tui"]);
        assert_eq!(parsed.is_ok(), cfg!(feature = "tui"));
    }

    #[test]
    fn parses_group_commands() {
        let id = "00000000-0000-0000-0000-000000000000";

        for args in [
            vec!["groups", "create", "--name", "a", "--organization-id", id],
            vec![
                "groups",
                "create",
                "--name",
                "a",
                "--organization-id",
                id,
                "--parent-group-id",
                id,
            ],
            vec!["groups", "add-member", "--group-id", id, "--user-id", id],
            vec!["groups", "remove-member", "--group-id", id, "--user-id", id],
            vec![
                "groups",
                "members",
                "--group-id",
                id,
                "--include-descendants",
            ],
        ] {
            let command = std::iter::once("magentos").chain(args.iter().copied());
            assert!(Cli::try_parse_from(command).is_ok(), "{args:?}");
        }
        // No user is selected anymore, so a membership names its user.
        assert!(
            Cli::try_parse_from(["magentos", "groups", "add-member", "--group-id", id]).is_err()
        );
    }

    #[test]
    fn parses_kubectl_style_get_and_inspect_commands() {
        assert!(Cli::try_parse_from(["magentos", "get", "repositories"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "magentos",
                "get",
                "tasks",
                "--repository-id",
                "00000000-0000-0000-0000-000000000000",
                "--status",
                "ready",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "magentos",
                "delete",
                "project",
                "00000000-0000-0000-0000-000000000000",
                "--force",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "magentos",
                "tree",
                "organization",
                "00000000-0000-0000-0000-000000000000",
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["magentos", "get", "groups", "--mine"]).is_err());
        assert!(
            Cli::try_parse_from([
                "magentos",
                "get",
                "group",
                "--parent-group-id",
                "00000000-0000-0000-0000-000000000000",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "magentos",
                "inspect",
                "task",
                "00000000-0000-0000-0000-000000000000",
            ])
            .is_ok()
        );
    }
}
