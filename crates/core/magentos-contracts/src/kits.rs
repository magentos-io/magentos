//! Kits: a language pack as a scope enables and limits it.
//!
//! Each scope (deployment, organisation, project, repository) keeps versioned
//! [`KitSettings`]. They only narrow: a lower scope can switch a kit off, lower
//! a limit, or take a host away, never the reverse. A task and the repository's
//! own `.magentos.toml` narrow further. `magentos_domain::run_profile`
//! resolves all of them into one profile.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{CommandsSpec, ScopeRef, ToolRef, UserId};

/// Which commands a sandbox may run. Each is wider than the one before.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ExecMode {
    /// Only the commands of the kit and of the repository's own checks.
    #[default]
    Preset,
    /// The programs the kit's commands use, and those a scope lists.
    Allowlist,
    /// Any command, still inside the sandbox.
    Any,
}

impl ExecMode {
    /// The name in documents and routes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preset => "preset",
            Self::Allowlist => "allowlist",
            Self::Any => "any",
        }
    }

    /// Parses a name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Preset, Self::Allowlist, Self::Any]
            .into_iter()
            .find(|mode| mode.as_str() == name)
    }
}

/// Resource limits of a sandbox. A missing limit is the one above's.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Limits {
    /// Memory in mebibytes.
    #[serde(default)]
    pub memory_mib: Option<u64>,
    /// CPU in thousandths of a core.
    #[serde(default)]
    pub cpu_millis: Option<u64>,
    /// How long one command may run, in seconds.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    /// How many processes a sandbox may have.
    #[serde(default)]
    pub processes: Option<u64>,
}

impl Limits {
    /// The limits of a sandbox no scope has limited.
    pub const DEFAULT: Self = Self {
        memory_mib: Some(4096),
        cpu_millis: Some(2000),
        timeout_seconds: Some(1800),
        processes: Some(512),
    };

    /// The tighter of each limit.
    #[must_use]
    pub fn narrow(self, other: Self) -> Self {
        fn tighter(a: Option<u64>, b: Option<u64>) -> Option<u64> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        }
        Self {
            memory_mib: tighter(self.memory_mib, other.memory_mib),
            cpu_millis: tighter(self.cpu_millis, other.cpu_millis),
            timeout_seconds: tighter(self.timeout_seconds, other.timeout_seconds),
            processes: tighter(self.processes, other.processes),
        }
    }
}

/// What a scope says of one kit.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitPolicy {
    /// Whether the kit is on here and below. Off at a scope is a ceiling: no
    /// scope below can turn it on again. On is a default that each scope
    /// below inherits and may switch off.
    pub enabled: bool,
    /// The package host presets the kit may use, a subset of its pack's.
    #[serde(default)]
    pub presets: Option<BTreeSet<String>>,
}

/// What a scope adds to the images of its kits. Builds install them, from
/// allowlisted repositories and the tool registry only.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ImageAdditions {
    /// System packages, `name` or `name=version`.
    #[serde(default)]
    pub apt: BTreeSet<String>,
    /// Tools from the registry.
    #[serde(default)]
    pub tools: BTreeSet<ToolRef>,
    /// Environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// One scope's kit settings.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitSettings {
    /// Whether kits are used at all. The widest scope that sets it decides,
    /// and a narrower one can only turn it off.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// The kits, by pack identifier.
    #[serde(default)]
    pub kits: BTreeMap<String, KitPolicy>,
    /// The widest command mode a sandbox may have.
    #[serde(default)]
    pub exec_mode: Option<ExecMode>,
    /// Programs allowed in `allowlist` mode, besides the kit's own.
    #[serde(default)]
    pub exec_allow: Option<BTreeSet<String>>,
    /// The hosts a sandbox may ever reach.
    #[serde(default)]
    pub network_hosts: Option<BTreeSet<String>>,
    /// Resource limits.
    #[serde(default)]
    pub limits: Limits,
    /// The tools that may be installed, by name or `name@version`.
    #[serde(default)]
    pub tools: Option<BTreeSet<String>>,
    /// Additions to the kits' images.
    #[serde(default)]
    pub image: ImageAdditions,
}

/// A scope's kit settings as the API reports them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitSettingsResponse {
    /// What the settings belong to.
    pub scope: ScopeRef,
    /// The version, from 1; 0 for a scope that never set any.
    pub version: i32,
    /// The settings.
    pub settings: KitSettings,
    /// Who defined them, when a user did.
    pub defined_by: Option<UserId>,
    /// When; absent for a scope that never set any.
    pub defined_at: Option<DateTime<Utc>>,
}

/// What a task asks for beyond its project: it can only narrow.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskOverrides {
    /// A narrower command mode.
    #[serde(default)]
    pub exec_mode: Option<ExecMode>,
    /// Fewer hosts.
    #[serde(default)]
    pub network_hosts: Option<BTreeSet<String>>,
    /// Tighter limits.
    #[serde(default)]
    pub limits: Limits,
}

/// What a repository's `.magentos.toml` says about its kit. The server keeps
/// only what narrows.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RepoKitConfig {
    /// The pack to use rather than the detected one.
    #[serde(default)]
    pub pack: Option<String>,
    /// Commands instead of the pack's. Only programs the kit already allows
    /// are kept, unless the mode is `any`.
    #[serde(default)]
    pub commands: Option<CommandsSpec>,
    /// A narrower command mode.
    #[serde(default)]
    pub exec_mode: Option<ExecMode>,
    /// Fewer hosts.
    #[serde(default)]
    pub network_hosts: Option<BTreeSet<String>>,
    /// Tighter limits.
    #[serde(default)]
    pub limits: Limits,
}

/// The pack a profile was resolved from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackRef {
    /// The pack's identifier.
    pub id: String,
    /// Its version.
    pub version: String,
}

/// Where a run gets a tool.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ToolSource {
    /// The kit's image has it.
    Image,
    /// The runner installs it into the kit's cache, from the registry, with
    /// the checksum, before the first command.
    Cache,
}

/// A tool a run needs, and where it comes from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ResolvedTool {
    /// The tool.
    pub tool: ToolRef,
    /// Where it comes from.
    pub source: ToolSource,
}

/// Everything a run may be and do: the one answer every scope's settings, the
/// task, and the repository's own file add up to. Each setting only narrows
/// what the scopes above it allowed.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunProfile {
    /// The pack in use; none when kits are off or nothing matched, and the
    /// repository's own checks run as they always did.
    pub pack: Option<PackRef>,
    /// Whether kits are on for the repository.
    pub kits_enabled: bool,
    /// The commands.
    pub commands: CommandsSpec,
    /// The tool versions the run requires.
    pub requires: BTreeMap<String, String>,
    /// The widest command mode.
    pub exec_mode: ExecMode,
    /// The programs `allowlist` mode accepts.
    pub exec_programs: BTreeSet<String>,
    /// The hosts the sandbox may ever reach, before a grant narrows them.
    pub network_hosts: BTreeSet<String>,
    /// The package host presets in use.
    pub presets: Vec<String>,
    /// The tools the run needs.
    pub tools: Vec<ResolvedTool>,
    /// The resource limits.
    pub limits: Limits,
    /// The base image of the kit.
    pub image_base: String,
    /// System packages the image installs.
    pub image_apt: BTreeSet<String>,
    /// Environment variables of every command.
    pub env: BTreeMap<String, String>,
    /// How test results are read.
    pub results: crate::ResultsSpec,
    /// Which level set each setting last: `organization <id>`,
    /// `repository .magentos.toml`, `task`, and so on.
    pub provenance: BTreeMap<String, String>,
    /// What a repository or task asked for that the scopes above refuse.
    pub ignored: Vec<String>,
}

/// Whether a command may run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ExecVerdict {
    /// It may.
    Allow,
    /// It may not.
    Deny {
        /// Why, for a person and for the agent.
        reason: String,
        /// The capability that would allow it, which an agent may request.
        request: Option<String>,
    },
}

impl ExecVerdict {
    /// Whether it allows.
    pub fn allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// `POST /v1/kits/profile`: what a repository's run would be.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProfileRequest {
    /// The repository.
    pub repository: uuid::Uuid,
    /// The names of the files at the top of the repository, to detect its
    /// language.
    #[serde(default)]
    pub files: Vec<String>,
    /// The extensions of the files anywhere in it, with their dot.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// The repository's own kit settings, as its `.magentos.toml` states.
    #[serde(default)]
    pub repo: RepoKitConfig,
    /// What the task narrows.
    #[serde(default)]
    pub task: TaskOverrides,
    /// A command to check against the resulting profile.
    #[serde(default)]
    pub check: Option<Vec<String>>,
    /// Whether the agent holds `io.magentos.exec.any`, for the check.
    #[serde(default)]
    pub exec_any: bool,
}

/// What `POST /v1/kits/profile` answers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProfileResponse {
    /// The profile.
    pub profile: RunProfile,
    /// The verdict on `check`, when one was given.
    pub verdict: Option<ExecVerdict>,
    /// The registry entries of the tools the profile names, with their
    /// downloads and checksums, for the runner to install.
    pub tool_specs: Vec<crate::ToolSpec>,
    /// The verified image of the kit, as `reference@digest`, when one was
    /// built; runs use it instead of the pack's base image.
    #[serde(default)]
    pub image: Option<String>,
    /// The other packs detected in the repository, in priority order, when it
    /// holds several languages. Each runs in a container of its own image,
    /// beside the main one, over the same checkout.
    #[serde(default)]
    pub also: Vec<PackProfile>,
}

/// The run of one more pack of a repository in several languages.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackProfile {
    /// The pack's own profile.
    pub profile: RunProfile,
    /// The registry entries of its tools.
    pub tool_specs: Vec<crate::ToolSpec>,
    /// Its verified image, when one was built.
    #[serde(default)]
    pub image: Option<String>,
}

/// The kits of a scope and the scopes above it, widest first.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitLayersResponse {
    /// Each scope that set some, widest first.
    pub layers: Vec<KitSettingsResponse>,
}

/// `PUT /v1/kits/settings`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SetKitSettingsRequest {
    /// The scope.
    pub scope: ScopeRef,
    /// Its settings.
    pub settings: KitSettings,
}

/// A tool as the catalog lists it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ToolSummary {
    /// The name.
    pub name: String,
    /// The version.
    pub version: String,
    /// The platforms it is available for.
    pub platforms: Vec<String>,
}

/// `GET /v1/kits/catalog`: what the deployment knows.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitCatalogResponse {
    /// The language packs.
    pub packs: Vec<crate::PackSummary>,
    /// The package host presets.
    pub presets: BTreeMap<String, crate::PresetSpec>,
    /// The tools kits may install.
    pub tools: Vec<ToolSummary>,
}

/// How far an image build got.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ImageStatus {
    /// Waiting for a runner that may build.
    Requested,
    /// A runner builds it.
    Building,
    /// Built, and the control plane has not checked it yet.
    Built,
    /// The control plane rendered the same Dockerfile again and accepted it:
    /// runs may use it.
    Verified,
    /// The build did not match what was rendered.
    Rejected,
    /// The build did not finish.
    Failed,
}

impl ImageStatus {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Building => "building",
            Self::Built => "built",
            Self::Verified => "verified",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
        }
    }

    /// Parses a stored name.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Requested,
            Self::Building,
            Self::Built,
            Self::Verified,
            Self::Rejected,
            Self::Failed,
        ]
        .into_iter()
        .find(|status| status.as_str() == name)
    }
}

/// An image of a kit, built from a rendered Dockerfile.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitImage {
    /// The image build.
    pub id: uuid::Uuid,
    /// The scope it was requested for.
    pub scope: ScopeRef,
    /// The pack.
    pub pack_id: String,
    /// The pack's version.
    pub pack_version: String,
    /// The Dockerfile the control plane rendered.
    pub dockerfile: String,
    /// Its SHA-256.
    pub dockerfile_sha256: String,
    /// The base image.
    pub base: String,
    /// The tools baked into it.
    pub baked: Vec<ToolRef>,
    /// How far it got.
    pub status: ImageStatus,
    /// Who asked, when a user did.
    pub requested_by: Option<UserId>,
    /// When.
    pub requested_at: DateTime<Utc>,
    /// The agent that builds or built it.
    pub built_by: Option<crate::AgentId>,
    /// The image's reference once built, such as `registry/kit:abc`.
    pub image_ref: Option<String>,
    /// Its digest, such as `sha256:...`.
    pub digest: Option<String>,
    /// Why it was rejected or failed.
    pub reason: Option<String>,
    /// When the control plane accepted it.
    pub verified_at: Option<DateTime<Utc>>,
}

/// `POST /v1/kits/images`: asks for an image of a pack at a scope.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RequestImageBuild {
    /// The scope whose settings the image is rendered from.
    pub scope: ScopeRef,
    /// The pack.
    pub pack: String,
}

/// What a runner reports of a build.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportImageBuild {
    /// Whether the build succeeded.
    pub ok: bool,
    /// The SHA-256 of the Dockerfile it built, which must be the rendered one.
    pub dockerfile_sha256: String,
    /// The image's reference.
    #[serde(default)]
    pub image_ref: Option<String>,
    /// The image's digest.
    #[serde(default)]
    pub digest: Option<String>,
    /// The end of the build's output, or why it failed.
    #[serde(default)]
    pub log: String,
}

/// `GET /v1/kits/images`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct KitImageList {
    /// The images, newest first.
    pub images: Vec<KitImage>,
}
