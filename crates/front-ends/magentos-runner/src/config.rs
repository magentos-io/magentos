//! `.magentos.toml`: how the runner starts a harness, which local checks gate
//! a proposal, and the prompt the model reads.
//!
//! Every section is optional. Without a file, an agent's harness comes from
//! the built-in presets, there are no checks, and the prompt is the built-in
//! one. The file is read from the developer's checkout, never from a task's
//! branch, so a task cannot change the commands the runner executes.

use std::{collections::BTreeMap, fmt, fs, io, path::Path, path::PathBuf, time::Duration};

use magentos_contracts::RunnerOffer;
use serde::{Deserialize, Deserializer, de};
use thiserror::Error;

use crate::{presets, prompt};

/// Name of the file, at the root of the working copy.
pub const CONFIG_FILE: &str = ".magentos.toml";
/// The only version of the file this runner reads.
pub const CONFIG_VERSION: u32 = 1;

/// The whole `.magentos.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Version of the file format; 1 when absent.
    #[serde(default = "config_version")]
    pub version: u32,
    /// How sessions find work and handle their worktrees.
    #[serde(default)]
    pub runner: RunnerConfig,
    /// When to renew a lease and when to give a task up.
    #[serde(default)]
    pub lease: LeaseConfig,
    /// Harnesses by name, which override or add to the presets. An agent's
    /// `harness` profile names the one it runs.
    #[serde(default)]
    pub harness: BTreeMap<String, HarnessConfig>,
    /// Commands that must pass in the worktree before a change is proposed.
    #[serde(default)]
    pub checks: Vec<Check>,
    /// The prompt the model reads.
    #[serde(default)]
    pub prompt: PromptConfig,
}

fn config_version() -> u32 {
    CONFIG_VERSION
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            runner: RunnerConfig::default(),
            lease: LeaseConfig::default(),
            harness: BTreeMap::new(),
            checks: Vec::new(),
            prompt: PromptConfig::default(),
        }
    }
}

/// `[runner]`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RunnerConfig {
    /// Sessions `magentos run` starts without `--agents`.
    pub agents: Option<u32>,
    /// Remote the runner fetches from and pushes to, with `git = "direct"`.
    pub remote: String,
    /// How sessions reach the repository's Git host.
    pub git: GitTransport,
    /// Directory of the worktrees, relative to the working copy.
    pub worktree_dir: PathBuf,
    /// Wait before asking again when no task is eligible.
    pub poll_interval: Span,
    /// How many sessions may run their checks at once: parallel builds of one
    /// project mostly compete for the same cores.
    pub max_parallel_checks: u32,
    /// Which worktrees survive their task.
    pub keep_worktree: KeepWorktree,
    /// Commit what the model left uncommitted before publishing.
    pub commit_leftovers: bool,
    /// Run the repository's commit hooks (`pre-commit` and the like) on the
    /// commits the runner makes itself. Off by default: hooks depend on the
    /// host's tools and paths, while `[[checks]]` run the same everywhere.
    pub commit_hooks: bool,
    /// Tell analytics how long each phase and check took and the model
    /// tokens used, under the agent's token. On by default; a deployment
    /// without analytics just ignores it.
    pub telemetry: bool,
    /// Where the harness and the checks run.
    pub executor: ExecutorConfig,
    /// What the host accepts: the repositories, the lowest priority, warm
    /// repositories only, and the longest wait for a slot. The planner never
    /// reserves a task for the host outside it.
    pub offer: RunnerOffer,
}

/// `[runner.executor]`: where the harness and the checks run.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ExecutorConfig {
    /// On the host, or in one container per task.
    pub kind: ExecutorKind,
    /// The image of the task containers; required with `kind = "docker"`.
    pub image: Option<String>,
    /// The Docker network of the task containers; Docker's default when
    /// absent. `"none"` cuts them off.
    pub network: Option<String>,
    /// More bind mounts, as `docker run --volume` takes them
    /// (`/host/path:/container/path[:ro]`).
    pub mounts: Vec<String>,
    /// How long a container's processes get to stop before they are killed.
    pub stop_timeout: Span,
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            kind: ExecutorKind::Host,
            image: None,
            network: None,
            mounts: Vec::new(),
            stop_timeout: Span::seconds(10),
        }
    }
}

/// Where the harness and the checks run.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutorKind {
    /// As processes of the runner's user, in the worktree.
    #[default]
    Host,
    /// In a Docker container per task, limited to the capacity the task
    /// reserves.
    Docker,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            agents: None,
            remote: "origin".to_owned(),
            git: GitTransport::Direct,
            worktree_dir: PathBuf::from(".magentos/worktrees"),
            poll_interval: Span::seconds(30),
            max_parallel_checks: 1,
            keep_worktree: KeepWorktree::OnFailure,
            commit_leftovers: true,
            commit_hooks: false,
            telemetry: true,
            executor: ExecutorConfig::default(),
            offer: RunnerOffer::default(),
        }
    }
}

/// How the runner's sessions fetch and push.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum GitTransport {
    /// Through `runner.remote`, with the developer's own Git credentials.
    #[default]
    Direct,
    /// Through the Magentos Git proxy, `<api>/git/<repository_id>.git`, each
    /// session with its agent's token: no Git host credential is needed, and
    /// a session can push only the branch of the lease it holds.
    Proxy,
}

/// Which worktrees the runner keeps after their task.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum KeepWorktree {
    /// Remove every worktree.
    Never,
    /// Keep the worktree of a task that was not proposed, for inspection.
    OnFailure,
    /// Keep every worktree.
    Always,
}

/// `[lease]`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LeaseConfig {
    /// How often a session looks for activity.
    pub heartbeat: Span,
    /// A session with no activity for this long gives its task up.
    pub idle_timeout: Span,
    /// Longest a session keeps one task, active or not.
    pub max_duration: Span,
}

impl Default for LeaseConfig {
    fn default() -> Self {
        Self {
            heartbeat: Span::seconds(15),
            idle_timeout: Span::seconds(10 * 60),
            max_duration: Span::seconds(60 * 60),
        }
    }
}

/// `[harness.<name>]`: how to start one harness.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HarnessConfig {
    /// Program and arguments. Placeholders: `{prompt}`, `{prompt_file}`,
    /// `{model}`, `{worktree}`, `{task_id}`, `{branch}`.
    pub command: Vec<String>,
    /// Appended when the agent declares a model, such as `["--model", "{model}"]`.
    #[serde(default)]
    pub model_args: Vec<String>,
    /// Appended once per command the model must be allowed to run (each check,
    /// and the Git commands it commits with), with `{command}` replaced; empty
    /// for a harness that needs no permission.
    #[serde(default)]
    pub allow_args: Vec<String>,
    /// How the prompt reaches the harness.
    #[serde(default)]
    pub prompt_via: PromptVia,
    /// Variables added to the harness's environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// How the prompt reaches the harness.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum PromptVia {
    /// Through `{prompt}` in the command.
    #[default]
    Arg,
    /// On standard input.
    Stdin,
    /// In a file whose path is `{prompt_file}` in the command.
    File,
}

/// `[[checks]]`: one command that must pass before a change is proposed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// Short name, shown in events and the prompt.
    pub name: String,
    /// The command: a string runs in the platform shell, a list runs as is.
    pub run: CommandLine,
    /// Longest the check may take; 30 minutes when absent.
    #[serde(default = "check_timeout")]
    pub timeout: Span,
    /// Variables added to the check's environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

fn check_timeout() -> Span {
    Span::seconds(30 * 60)
}

/// A command, as a shell line or as a program and its arguments.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum CommandLine {
    /// Run by `sh -c` (`cmd /C` on Windows).
    Shell(String),
    /// Run directly.
    Argv(Vec<String>),
}

impl fmt::Display for CommandLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shell(line) => formatter.write_str(line),
            Self::Argv(argv) => formatter.write_str(&argv.join(" ")),
        }
    }
}

/// `[prompt]`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct PromptConfig {
    /// The template itself.
    pub template: Option<String>,
    /// A file holding the template, relative to the working copy.
    pub template_file: Option<PathBuf>,
    /// Times the harness is started again, with the failure, after the checks
    /// failed.
    pub fix_rounds: u32,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            template: None,
            template_file: None,
            fix_rounds: 1,
        }
    }
}

/// A duration written `30s`, `10m`, `2h`, `1d`, or as a number of seconds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Span(pub Duration);

impl Span {
    /// `seconds` seconds.
    pub const fn seconds(seconds: u64) -> Self {
        Self(Duration::from_secs(seconds))
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Seconds(u32),
            Text(String),
        }
        let seconds = match Raw::deserialize(deserializer)? {
            Raw::Seconds(0) => {
                return Err(de::Error::custom("a duration must be longer than zero"));
            }
            Raw::Seconds(seconds) => seconds,
            Raw::Text(text) => magentos_client::parse_lifetime(&text).map_err(de::Error::custom)?,
        };
        Ok(Self::seconds(u64::from(seconds)))
    }
}

/// Why a configuration cannot be used.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
    /// The file is not valid TOML for this schema.
    #[error("{CONFIG_FILE} is invalid: {0}")]
    Parse(String),
    /// The file is well-formed but says something the runner cannot do.
    #[error("{CONFIG_FILE}: {0}")]
    Invalid(String),
    /// No harness is configured or built in under the agent's harness name.
    #[error(
        "no harness named {0:?}: add [harness.{0}] to {CONFIG_FILE}, or enroll the agent \
         with --harness claude-code, codex, or opencode"
    )]
    UnknownHarness(String),
    /// The agent declares no harness.
    #[error("agent {0} declares no harness: enroll it again with --harness, such as claude-code")]
    NoHarness(String),
}

impl Config {
    /// Reads `path`, or the defaults when it does not exist, and checks it.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Read {
                path: path.to_owned(),
                source,
            }),
        }
    }

    /// Parses and checks the text of a `.magentos.toml`.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self =
            toml::from_str(text).map_err(|error| ConfigError::Parse(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |message: &str| Err(ConfigError::Invalid(message.to_owned()));
        if self.version != CONFIG_VERSION {
            return invalid("version must be 1");
        }
        if self.runner.remote.trim().is_empty() {
            return invalid("runner.remote must name a Git remote");
        }
        if self.runner.max_parallel_checks == 0 {
            return invalid("runner.max_parallel_checks must be at least 1");
        }
        if self.runner.agents == Some(0) {
            return invalid("runner.agents must be at least 1");
        }
        if self.lease.heartbeat >= self.lease.idle_timeout {
            return invalid("lease.heartbeat must be shorter than lease.idle_timeout");
        }
        if self.lease.idle_timeout > self.lease.max_duration {
            return invalid("lease.idle_timeout must not exceed lease.max_duration");
        }
        for (name, harness) in &self.harness {
            if harness
                .command
                .first()
                .is_none_or(|program| program.trim().is_empty())
            {
                return Err(ConfigError::Invalid(format!(
                    "harness.{name}.command must name a program"
                )));
            }
        }
        let mut names = std::collections::HashSet::new();
        for check in &self.checks {
            if check.name.trim().is_empty() || !names.insert(check.name.as_str()) {
                return Err(ConfigError::Invalid(format!(
                    "check names must be present and unique: {:?}",
                    check.name
                )));
            }
            let empty = match &check.run {
                CommandLine::Shell(line) => line.trim().is_empty(),
                CommandLine::Argv(argv) => argv.is_empty(),
            };
            if empty {
                return Err(ConfigError::Invalid(format!(
                    "check {} has an empty command",
                    check.name
                )));
            }
        }
        let executor = &self.runner.executor;
        if executor.kind == ExecutorKind::Docker
            && executor
                .image
                .as_deref()
                .is_none_or(|image| image.trim().is_empty())
        {
            return invalid("runner.executor.image must name an image with kind = \"docker\"");
        }
        if executor.mounts.iter().any(|mount| !mount.contains(':')) {
            return invalid("each runner.executor.mounts entry is /host/path:/container/path");
        }
        if self.prompt.template.is_some() && self.prompt.template_file.is_some() {
            return invalid("set prompt.template or prompt.template_file, not both");
        }
        if let Some(template) = &self.prompt.template {
            prompt::validate(template).map_err(|error| ConfigError::Invalid(error.to_string()))?;
        }
        Ok(())
    }

    /// The prompt template: the configured one, read from `root` when it is a
    /// file, or the built-in one. A template file is checked here.
    pub fn template(&self, root: &Path) -> Result<String, ConfigError> {
        if let Some(template) = &self.prompt.template {
            return Ok(template.clone());
        }
        let Some(file) = &self.prompt.template_file else {
            return Ok(prompt::DEFAULT_TEMPLATE.to_owned());
        };
        let path = root.join(file);
        let template = fs::read_to_string(&path).map_err(|source| ConfigError::Read {
            path: path.clone(),
            source,
        })?;
        prompt::validate(&template)
            .map_err(|error| ConfigError::Invalid(format!("{}: {error}", path.display())))?;
        Ok(template)
    }

    /// The harness that agent `agent` runs, from its `harness` profile.
    pub fn harness_for(
        &self,
        agent: &str,
        harness: Option<&str>,
    ) -> Result<HarnessConfig, ConfigError> {
        let name = harness.ok_or_else(|| ConfigError::NoHarness(agent.to_owned()))?;
        self.harness
            .get(name)
            .cloned()
            .or_else(|| presets::preset(name))
            .ok_or_else(|| ConfigError::UnknownHarness(name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let config = Config::parse("").unwrap();

        assert_eq!(config, Config::default());
        assert_eq!(config.runner.remote, "origin");
        assert_eq!(config.runner.git, GitTransport::Direct);
        assert_eq!(config.lease.idle_timeout, Span::seconds(600));
        assert_eq!(config.prompt.fix_rounds, 1);
    }

    #[test]
    fn a_full_file_reads_every_section() {
        let config = Config::parse(
            r#"
            version = 1
            [runner]
            agents = 3
            git = "proxy"
            poll_interval = "1m"
            keep_worktree = "always"
            [lease]
            heartbeat = 5
            idle_timeout = "2m"
            max_duration = "1h"
            [harness.mine]
            command = ["my-agent", "{prompt}"]
            prompt_via = "stdin"
            env = { A = "1" }
            [[checks]]
            name = "fmt"
            run = "cargo fmt --check"
            [[checks]]
            name = "test"
            run = ["cargo", "test"]
            timeout = "20m"
            [prompt]
            template = "Do {{task.title}}"
            fix_rounds = 0
            "#,
        )
        .unwrap();

        assert_eq!(config.runner.agents, Some(3));
        assert_eq!(config.runner.poll_interval, Span::seconds(60));
        assert_eq!(config.runner.keep_worktree, KeepWorktree::Always);
        assert_eq!(config.runner.git, GitTransport::Proxy);
        assert_eq!(config.lease.heartbeat, Span::seconds(5));
        assert_eq!(config.harness["mine"].prompt_via, PromptVia::Stdin);
        assert_eq!(
            config.checks[0].run,
            CommandLine::Shell("cargo fmt --check".into())
        );
        assert_eq!(config.checks[0].timeout, Span::seconds(1800));
        assert_eq!(config.checks[1].run.to_string(), "cargo test");
        assert_eq!(config.prompt.fix_rounds, 0);
    }

    #[test]
    fn unknown_keys_and_inconsistent_values_are_refused() {
        for text in [
            "colour = 1",
            "[runner]\nremot = \"origin\"",
            "version = 2",
            "[lease]\nheartbeat = \"10m\"\nidle_timeout = \"5m\"",
            "[lease]\nidle_timeout = \"2h\"",
            "[lease]\nheartbeat = 0",
            "[runner]\nmax_parallel_checks = 0",
            "[harness.x]\ncommand = []",
            "[[checks]]\nname = \"a\"\nrun = \"x\"\n[[checks]]\nname = \"a\"\nrun = \"y\"",
            "[[checks]]\nname = \"a\"\nrun = \" \"",
            "[prompt]\ntemplate = \"{{nope}}\"",
            "[prompt]\ntemplate = \"x\"\ntemplate_file = \"p.md\"",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_configured_harness_wins_over_the_preset() {
        let config = Config::parse("[harness.claude-code]\ncommand = [\"my-claude\"]").unwrap();

        assert_eq!(
            config
                .harness_for("a", Some("claude-code"))
                .unwrap()
                .command,
            ["my-claude"]
        );
        assert_eq!(
            config.harness_for("a", Some("opencode")).unwrap().command[0],
            "opencode"
        );
        assert!(matches!(
            config.harness_for("a", Some("vim")),
            Err(ConfigError::UnknownHarness(_))
        ));
        assert!(matches!(
            config.harness_for("a", None),
            Err(ConfigError::NoHarness(_))
        ));
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let path = std::env::temp_dir().join("magentos-runner-no-such-file.toml");

        assert_eq!(Config::load(&path).unwrap(), Config::default());
    }
}
