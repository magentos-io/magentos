//! The runner's configuration, from two places.
//!
//! The host's file (`.magentos/runner.toml`) says how this machine works: how
//! harnesses start, where they run, and what the host accepts. A repository's
//! `.magentos.toml`, read from its default branch and never from a task's
//! branch, says what its tasks need: the checks, the prompt, and the lease
//! timings. A runner serves many repositories, so nothing a repository says
//! changes how the machine runs them.
//!
//! Every section of both files is optional.

use std::{collections::BTreeMap, fmt, fs, io, path::Path, path::PathBuf, time::Duration};

use magentos_contracts::RunnerOffer;
use serde::{Deserialize, Deserializer, de};
use thiserror::Error;

use crate::{presets, prompt};

/// Name of a repository's file, at its root.
pub const CONFIG_FILE: &str = ".magentos.toml";
/// The host's file, relative to the runner's directory.
pub const HOST_CONFIG_FILE: &str = ".magentos/runner.toml";
/// The only version of the file this runner reads.
pub const CONFIG_VERSION: u32 = 1;

/// The host's configuration; with [`Config::with_repository`], the one a
/// task is worked with.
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
    /// What the repository says of its kit; only what narrows is kept.
    #[serde(default)]
    pub kit: magentos_contracts::RepoKitConfig,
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
            kit: magentos_contracts::RepoKitConfig::default(),
        }
    }
}

/// A repository's `.magentos.toml`: the part of the configuration a
/// repository decides.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RepositoryConfig {
    /// Version of the file format; 1 when absent.
    pub version: Option<u32>,
    /// When to renew a lease and when to give a task up.
    pub lease: Option<LeaseConfig>,
    /// Commands that must pass in the worktree before a change is proposed.
    pub checks: Vec<Check>,
    /// The prompt the model reads.
    pub prompt: PromptConfig,
    /// What the repository says of its kit: a pack, commands, and limits.
    pub kit: magentos_contracts::RepoKitConfig,
    /// The host's to decide: read, then ignored.
    runner: Option<toml::Value>,
    /// The host's to decide: read, then ignored.
    harness: Option<toml::Value>,
}

impl RepositoryConfig {
    /// Parses the text of a repository's file. What it says is checked by
    /// [`Config::with_repository`].
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self =
            toml::from_str(text).map_err(|error| ConfigError::Parse(error.to_string()))?;
        if config
            .version
            .is_some_and(|version| version != CONFIG_VERSION)
        {
            return Err(ConfigError::Invalid("version must be 1".to_owned()));
        }
        Ok(config)
    }

    /// The sections the runner does not take from a repository.
    pub fn ignored(&self) -> Vec<&'static str> {
        [
            (self.runner.is_some(), "[runner]"),
            (self.harness.is_some(), "[harness]"),
        ]
        .into_iter()
        .filter_map(|(present, section)| present.then_some(section))
        .collect()
    }
}

/// `[runner]`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RunnerConfig {
    /// Sessions `magentos run` starts without `--agents`.
    pub agents: Option<u32>,
    /// Ignored: the runner reaches repositories through the Git proxy only.
    /// Read so that files naming it still parse.
    pub remote: Option<String>,
    /// Ignored, like `remote`.
    pub git: Option<String>,
    /// Where the repositories are cloned, as bare `<id>.git` directories.
    /// `--cache-dir` wins; else the system's temporary directory with the
    /// Docker executor (its clones are disposable), else
    /// `~/.cache/magentos/runner`.
    pub cache_dir: Option<PathBuf>,
    /// Directory of the worktrees, relative to the repository's cache.
    pub worktree_dir: PathBuf,
    /// Wait before asking again when no task is eligible.
    pub poll_interval: Span,
    /// How many sessions may run their checks at once: parallel builds of one
    /// project mostly compete for the same cores.
    pub max_parallel_checks: u32,
    /// Which worktrees survive their task.
    pub keep_worktree: KeepWorktree,
    /// How long a repository's clone may sit unused before the runner
    /// deletes it when it starts: a duration, or `"never"`. A clone holding
    /// work that was not pushed is kept whatever its age.
    pub cache_retention: Retention,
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
    /// Send the redacted output of the harness and the checks to Magentos
    /// while a task runs, so people can watch it. On by default; off, only
    /// what the attempt is doing is sent.
    pub live_output: bool,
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
    /// The image of the task containers. Optional: a kit image the server
    /// verified, or `images` for the detected pack, is used first. With
    /// neither, a task refuses to start.
    pub image: Option<String>,
    /// The image of a task by the pack detected for its repository, such as
    /// `"io.magentos.lang.rust" = "ghcr.io/acme/dev-rust:1"`. Each holds the
    /// harness, Git, and that language's toolchain. A kit image the server
    /// verified comes first, and `image` is the default.
    pub images: BTreeMap<String, String>,
    /// Host environment variables copied into the task containers when they
    /// are set, such as `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN`: the
    /// harness runs in the container, where the host's login is not.
    pub pass_env: Vec<String>,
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
            images: BTreeMap::new(),
            pass_env: Vec::new(),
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
            remote: None,
            git: None,
            cache_dir: None,
            worktree_dir: PathBuf::from(".magentos/worktrees"),
            poll_interval: Span::seconds(30),
            max_parallel_checks: 1,
            keep_worktree: KeepWorktree::OnFailure,
            cache_retention: Retention::default(),
            commit_leftovers: true,
            commit_hooks: false,
            telemetry: true,
            live_output: true,
            executor: ExecutorConfig::default(),
            offer: RunnerOffer::default(),
        }
    }
}

/// How long unused clones are kept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retention {
    /// Clones are never deleted.
    Never,
    /// Deleted once unused for this long.
    For(Span),
}

impl Default for Retention {
    fn default() -> Self {
        Self::For(Span::seconds(30 * 24 * 60 * 60))
    }
}

impl<'de> Deserialize<'de> for Retention {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.trim() == "never" {
            return Ok(Self::Never);
        }
        magentos_client::parse_lifetime(&text)
            .map(|seconds| Self::For(Span::seconds(u64::from(seconds))))
            .map_err(de::Error::custom)
    }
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
    /// How long the harness waits for a reply when the model asked the
    /// people watching a question; `0s` never waits, and the model is not
    /// told it may ask. Always shorter than `idle_timeout`.
    pub reply_wait: Span,
}

impl LeaseConfig {
    /// How long a question waits for a reply: [`Self::reply_wait`], cut so
    /// that the wait never reads as idleness.
    pub fn effective_reply_wait(&self) -> Duration {
        self.reply_wait.0.min(
            self.idle_timeout
                .0
                .saturating_sub(self.heartbeat.0.saturating_mul(2)),
        )
    }
}

impl Default for LeaseConfig {
    fn default() -> Self {
        Self {
            heartbeat: Span::seconds(15),
            idle_timeout: Span::seconds(10 * 60),
            max_duration: Span::seconds(60 * 60),
            reply_wait: Span::seconds(5 * 60),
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
    /// Appended instead of `allow_args` for a read-only run (a discussion),
    /// such as `["--tools", "Read,Grep,Glob"]`: it must leave the model no
    /// way to edit, run commands, or commit. Empty when the harness has no
    /// such switch, which leaves the prompt as the only rule.
    #[serde(default)]
    pub read_only_args: Vec<String>,
    /// How the prompt reaches the harness.
    #[serde(default)]
    pub prompt_via: PromptVia,
    /// Variables added to the harness's environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Where the harness looks for skills, relative to the worktree, such as
    /// `.claude/skills`. The task's approved skills are written there before
    /// the harness starts; a harness without it receives none. Only the host
    /// sets it (docs/adr/0006).
    #[serde(default)]
    pub skills_dir: Option<String>,
    /// How messages sent during the attempt reach it.
    #[serde(default)]
    pub input: InputMode,
}

/// How messages reach a harness.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum InputMode {
    /// The harness reads Claude Code's `stream-json` on standard input: the
    /// prompt goes there too, whatever `prompt_via` says, and messages follow
    /// while it works.
    StreamJson,
    /// One more round once the current one ends, with the messages in its
    /// prompt. Works with any harness.
    #[default]
    NextRound,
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
    /// Which sidecar container runs it: the extra packs of a repository in
    /// several languages each have one. Set by the kit, never by a file.
    #[serde(skip)]
    pub sidecar: Option<usize>,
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
    /// Not run: the kit's policy refused it, with this reason. Never read
    /// from a file.
    #[serde(skip_deserializing)]
    Refused(String),
}

impl fmt::Display for CommandLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shell(line) => formatter.write_str(line),
            Self::Argv(argv) => formatter.write_str(&argv.join(" ")),
            Self::Refused(reason) => write!(formatter, "refused: {reason}"),
        }
    }
}

/// `[prompt]`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct PromptConfig {
    /// The template itself.
    pub template: Option<String>,
    /// A file holding the template, relative to the repository's root.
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

    /// Reads a file the caller named: unlike [`Config::load`], a missing file
    /// is an error, never the defaults.
    pub fn load_named(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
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
                CommandLine::Refused(_) => false,
            };
            if empty {
                return Err(ConfigError::Invalid(format!(
                    "check {} has an empty command",
                    check.name
                )));
            }
        }
        let executor = &self.runner.executor;
        if executor
            .image
            .as_deref()
            .is_some_and(|image| image.trim().is_empty())
        {
            return invalid("runner.executor.image is empty: name an image or leave it out");
        }
        if let Some((pack, _)) = executor
            .images
            .iter()
            .find(|(pack, image)| pack.trim().is_empty() || image.trim().is_empty())
        {
            return invalid(&format!(
                "runner.executor.images maps a pack identifier to an image, and {pack:?} has none"
            ));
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

    /// What the host's file says that the runner does not take from it.
    pub fn ignored_in_host_file(text: &str) -> Vec<&'static str> {
        let table: toml::Table = toml::from_str(text).unwrap_or_default();
        let mut ignored = Vec::new();
        if table.contains_key("checks") || table.contains_key("prompt") {
            ignored.push("[[checks]] and [prompt] come from each repository's .magentos.toml");
        }
        if table
            .get("runner")
            .and_then(toml::Value::as_table)
            .is_some_and(|runner| runner.contains_key("remote") || runner.contains_key("git"))
        {
            ignored.push("runner.remote and runner.git: repositories go through the Git proxy");
        }
        ignored
    }

    /// The configuration of a task of a repository whose file is
    /// `repository`: its checks, prompt, and lease timings on top of the
    /// host's. The host's `lease.max_duration` stays the longest a task takes.
    pub fn with_repository(&self, repository: RepositoryConfig) -> Result<Self, ConfigError> {
        let mut config = self.clone();
        config.checks = repository.checks;
        config.prompt = repository.prompt;
        config.kit = repository.kit;
        if let Some(mut lease) = repository.lease {
            lease.max_duration = lease.max_duration.min(self.lease.max_duration);
            lease.idle_timeout = lease.idle_timeout.min(lease.max_duration);
            config.lease = lease;
        }
        config.validate()?;
        Ok(config)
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
        assert_eq!(config.runner.git.as_deref(), Some("proxy"));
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

    #[test]
    fn a_repository_decides_its_checks_prompt_and_lease_within_the_hosts() {
        let host = Config::parse(
            "[lease]\nmax_duration = \"30m\"\n\n[[checks]]\nname = \"host\"\nrun = \"true\"\n",
        )
        .unwrap();
        let repository = RepositoryConfig::parse(
            "[lease]\nidle_timeout = \"2h\"\nmax_duration = \"4h\"\n\n\
             [[checks]]\nname = \"repo\"\nrun = \"true\"\n\n\
             [runner]\nagents = 9\n",
        )
        .unwrap();
        assert_eq!(repository.ignored(), ["[runner]"]);

        let merged = host.with_repository(repository).unwrap();

        assert_eq!(merged.checks.len(), 1);
        assert_eq!(merged.checks[0].name, "repo");
        assert_eq!(merged.lease.max_duration, Span::seconds(30 * 60));
        assert_eq!(merged.lease.idle_timeout, Span::seconds(30 * 60));
        assert_eq!(merged.runner, host.runner);

        let silent = host.with_repository(RepositoryConfig::default()).unwrap();
        assert!(silent.checks.is_empty(), "a host's checks are no one's");
        assert_eq!(silent.lease, host.lease);
    }

    #[test]
    fn a_repository_file_is_checked() {
        assert!(RepositoryConfig::parse("surprise = 1\n").is_err());
        assert!(RepositoryConfig::parse("version = 2\n").is_err());
        let empty_check = RepositoryConfig::parse("[[checks]]\nname = \"a\"\nrun = \"\"\n");
        assert!(
            Config::default()
                .with_repository(empty_check.unwrap())
                .is_err()
        );
    }

    #[test]
    fn clones_are_kept_a_month_unless_the_host_says_otherwise() {
        let retention =
            |text: &str| Config::parse(text).map(|config| config.runner.cache_retention);
        assert_eq!(
            retention("").unwrap(),
            Retention::For(Span::seconds(2_592_000))
        );
        assert_eq!(
            retention("[runner]\ncache_retention = \"never\"\n").unwrap(),
            Retention::Never
        );
        assert_eq!(
            retention("[runner]\ncache_retention = \"7d\"\n").unwrap(),
            Retention::For(Span::seconds(604_800))
        );
        assert!(retention("[runner]\ncache_retention = \"soon\"\n").is_err());
    }

    #[test]
    fn what_a_host_file_says_in_vain_is_named() {
        assert!(Config::ignored_in_host_file("[runner]\nagents = 2\n").is_empty());
        let old = "[runner]\ngit = \"proxy\"\n\n[[checks]]\nname = \"a\"\nrun = \"true\"\n";
        assert!(Config::parse(old).is_ok());
        assert_eq!(Config::ignored_in_host_file(old).len(), 2);
    }
}

#[cfg(test)]
mod image_map_tests {
    use super::*;

    #[test]
    fn each_pack_can_have_its_own_image_and_an_empty_one_is_refused() {
        let text = "[runner.executor]\nkind = \"docker\"\nimage = \"dev:1\"\n[runner.executor.images]\n\"io.magentos.lang.rust\" = \"dev-rust:1\"\n\"io.magentos.lang.go\" = \"dev-go:1\"\n";

        let config = Config::parse(text).unwrap();

        assert_eq!(config.runner.executor.images.len(), 2);
        assert_eq!(
            config.runner.executor.images["io.magentos.lang.go"],
            "dev-go:1"
        );
        let blank = text.replace("dev-go:1", " ");
        assert!(Config::parse(&blank).is_err());
    }
}
