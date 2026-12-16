//! A task's kit: the run profile the server resolved, and what the runner
//! does with it.
//!
//! When kits are on for a repository, the commands that run are the profile's,
//! not the repository's alone. Each one passes through the profile's
//! `permits` before it starts, and the runner never runs one that fails:
//! the check fails with the reason and, where an agent could ask for more,
//! the capability to request. The sandbox follows the profile as well: its
//! limits, its tools, and the hosts it may reach, through a proxy of its own
//! (see [`crate::egress`]).
//!
//! With kits off, nothing here runs and the session works as it always did.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use magentos_client::ApiClient;
use magentos_contracts::{
    CanRequest, CommandsSpec, ExecMode, Params, ProfileRequest, RepositoryId, RunProfile, ScopeRef,
    ToolSpec, access_capability,
};
use magentos_domain::run_profile::{mode_for, permits, plan};

use crate::{
    config::{Check, CommandLine, Span},
    egress::{Egress, EgressEvent},
    executor::Hardening,
    tools::{self, Installed},
};

/// The directories searched for the language of a repository, and how deep.
const FACTS_DEPTH: usize = 4;
const SKIPPED: [&str; 5] = [".git", "node_modules", "target", ".venv", "vendor"];

/// A task's kit, ready to run.
pub struct KitRun {
    profile: RunProfile,
    tool_specs: Vec<ToolSpec>,
    image: Option<String>,
    has_exec_any: bool,
    hosts: BTreeSet<String>,
    egress: Option<Egress>,
    installed: Vec<Installed>,
    in_container: bool,
    /// The other packs of a repository in several languages, each with its
    /// own image, container, tools, and proxy.
    also: Vec<KitRun>,
}

impl KitRun {
    /// Resolves the kit of a task's repository, or none when kits are off or
    /// no pack matches. An error means the server refused the profile, which
    /// the session reports.
    pub async fn resolve(
        api: &ApiClient,
        courier: &crate::courier::Courier,
        repository: RepositoryId,
        facts: (Vec<String>, Vec<String>),
        kit: &magentos_contracts::RepoKitConfig,
        in_container: bool,
    ) -> Result<Option<Self>, String> {
        let (files, extensions) = facts;
        let request = ProfileRequest {
            repository: repository.0,
            files,
            extensions,
            repo: kit.clone(),
            ..ProfileRequest::default()
        };
        let response = match courier.profile(api, &request).await {
            Ok(response) => response,
            // A server that predates kits has none to give.
            Err(error) if error.http_status == Some(404) => return Ok(None),
            Err(error) => return Err(format!("cannot read the kit of the repository: {error}")),
        };
        let profile = response.profile;
        if !profile.kits_enabled || profile.pack.is_none() {
            return Ok(None);
        }
        let mut also = Vec::new();
        for other in response.also {
            also.push(
                Self::from_profile(
                    api,
                    repository,
                    other.profile,
                    other.tool_specs,
                    other.image,
                    in_container,
                )
                .await,
            );
        }
        let mut primary = Self::from_profile(
            api,
            repository,
            profile,
            response.tool_specs,
            response.image,
            in_container,
        )
        .await;
        primary.also = also;
        Ok(Some(primary))
    }

    /// The kit of one pack: what the agent may do under its profile.
    async fn from_profile(
        api: &ApiClient,
        repository: RepositoryId,
        profile: magentos_contracts::RunProfile,
        tool_specs: Vec<ToolSpec>,
        image: Option<String>,
        in_container: bool,
    ) -> Self {
        let scope = ScopeRef::repository(repository.0);
        let can = |capability: &str| {
            let request = CanRequest {
                capability: capability.to_owned(),
                params: Params::none(),
                scope: Some(scope),
                subject: None,
                admin: false,
            };
            async move { api.access_can(&request).await }
        };
        let has_exec_any = can(access_capability::EXEC_ANY)
            .await
            .map(|answer| answer.decision.allowed)
            .unwrap_or(false);
        let hosts = match can(access_capability::EXEC_NETWORK).await {
            Ok(answer) if answer.decision.allowed => match answer.decision.params.set("hosts") {
                Some(granted) => profile
                    .network_hosts
                    .intersection(granted)
                    .cloned()
                    .collect(),
                // A grant without a list is the kit's own hosts.
                None => profile.network_hosts.clone(),
            },
            _ => BTreeSet::new(),
        };
        Self {
            profile,
            tool_specs,
            image,
            has_exec_any,
            hosts,
            egress: None,
            installed: Vec::new(),
            in_container,
            also: Vec::new(),
        }
    }

    /// The kits of the other packs, in the order of their containers.
    pub fn also(&self) -> &[KitRun] {
        &self.also
    }

    /// Prepares the other packs' kits too.
    pub async fn prepare_all(&mut self, tools_root: &Path) -> Result<(), String> {
        self.prepare(tools_root).await?;
        for other in &mut self.also {
            other.prepare(tools_root).await?;
        }
        Ok(())
    }

    /// The checks of every pack: the main pack's, then each other pack's,
    /// which run in the sidecar container of their pack, or on the host when
    /// there is none.
    pub fn all_checks(
        &self,
        worktree: &Path,
        repository: &[Check],
        tools_root: &Path,
    ) -> Vec<Check> {
        let mut checks = self.checks(worktree, repository, tools_root);
        for (index, other) in self.also.iter().enumerate() {
            // The repository's own checks run once, in the main container.
            for mut check in other.checks(worktree, &[], tools_root) {
                check.sidecar = self.in_container.then_some(index);
                check.name = format!("{} ({})", check.name, other.pack());
                checks.push(check);
            }
        }
        checks
    }

    /// The pack in use, for messages.
    pub fn pack(&self) -> String {
        self.profile
            .pack
            .as_ref()
            .map(|pack| format!("{} {}", pack.id, pack.version))
            .unwrap_or_default()
    }

    /// What the profile refused of what the repository or task asked for.
    pub fn ignored(&self) -> &[String] {
        &self.profile.ignored
    }

    /// The command mode the agent has.
    pub fn mode(&self) -> ExecMode {
        mode_for(&self.profile, self.has_exec_any && self.in_container)
    }

    /// Starts the proxy when the sandbox may reach hosts, and installs the
    /// tools the image lacks into `tools_root`.
    pub async fn prepare(&mut self, tools_root: &Path) -> Result<(), String> {
        if !self.hosts.is_empty() {
            let egress = Egress::start(self.hosts.clone())
                .await
                .map_err(|error| format!("cannot start the egress proxy: {error}"))?;
            self.egress = Some(egress);
        }
        let needed: Vec<ToolSpec> = self
            .profile
            .tools
            .iter()
            .filter(|resolved| resolved.source == magentos_contracts::ToolSource::Cache)
            .filter_map(|resolved| {
                self.tool_specs
                    .iter()
                    .find(|spec| {
                        spec.name == resolved.tool.name && spec.version == resolved.tool.version
                    })
                    .cloned()
            })
            .collect();
        if !needed.is_empty() {
            tokio::fs::create_dir_all(tools_root)
                .await
                .map_err(|error| format!("cannot create the tool cache: {error}"))?;
            self.installed =
                tools::install(tools_root, &needed, &tools::platform(self.in_container)).await?;
        }
        Ok(())
    }

    /// The identifier of the pack in use.
    pub fn pack_id(&self) -> Option<&str> {
        self.profile.pack.as_ref().map(|pack| pack.id.as_str())
    }

    /// What the container is closed to: the profile's limits, the proxy, and
    /// the tool cache. Its image is the kit's verified one, else the host's
    /// image for the detected pack, else none, which leaves the host's default.
    pub fn hardening(
        &self,
        tools_root: Option<&Path>,
        images: &BTreeMap<String, String>,
    ) -> Hardening {
        Hardening {
            memory_mib: self.profile.limits.memory_mib,
            cpu_millis: self.profile.limits.cpu_millis,
            processes: self.profile.limits.processes,
            network: self.egress.is_some(),
            tools_root: tools_root
                .filter(|_| !self.installed.is_empty())
                .map(Path::to_path_buf),
            image: self
                .image
                .clone()
                .or_else(|| self.pack_id().and_then(|pack| images.get(pack).cloned())),
        }
    }

    /// The directories of the installed tools, relative to the cache.
    pub fn tool_dirs(&self) -> Vec<PathBuf> {
        self.installed
            .iter()
            .map(|installed| installed.bin_dir.clone())
            .collect()
    }

    /// The variables every command gets: the profile's, the proxy's, and for
    /// a command on the host the tools' directories ahead of its `PATH`.
    pub fn environment(&self, tools_root: &Path) -> BTreeMap<String, String> {
        let mut variables = self.profile.env.clone();
        if let Some(egress) = &self.egress {
            let host = if self.in_container {
                "host.docker.internal"
            } else {
                "127.0.0.1"
            };
            variables.extend(egress.environment(host));
        }
        if !self.in_container && !self.installed.is_empty() {
            let mut paths: Vec<PathBuf> = self
                .installed
                .iter()
                .map(|installed| tools_root.join(&installed.bin_dir))
                .collect();
            if let Some(current) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&current));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                variables.insert("PATH".to_owned(), joined.to_string_lossy().into_owned());
            }
        }
        variables
    }

    /// The checks of the task: the kit's commands in order, then the
    /// repository's own that the profile allows. A command the profile
    /// refuses becomes a check that fails and says why.
    pub fn checks(&self, worktree: &Path, repository: &[Check], tools_root: &Path) -> Vec<Check> {
        let environment = self.environment(tools_root);
        let timeout = Span::seconds(self.profile.limits.timeout_seconds.unwrap_or(1800));
        let make = |phase: &str, argv: &[String]| -> Check {
            let name = format!("{phase}: {}", argv.join(" "));
            let run = match permits(&self.profile, argv, self.has_exec_any && self.in_container) {
                magentos_contracts::ExecVerdict::Allow => CommandLine::Argv(argv.to_vec()),
                magentos_contracts::ExecVerdict::Deny { reason, request } => {
                    CommandLine::Refused(match request {
                        Some(capability) => {
                            format!("{reason}; an agent may ask for {capability}")
                        }
                        None => reason,
                    })
                }
            };
            Check {
                name,
                run,
                timeout,
                env: environment.clone().into_iter().collect(),
                sidecar: None,
            }
        };
        let mut checks: Vec<Check> =
            plan(&self.profile.commands, |file| worktree.join(file).exists())
                .into_iter()
                .map(|(phase, argv)| make(phase, argv))
                .collect();
        for own in repository {
            let own = match &own.run {
                CommandLine::Argv(argv) => {
                    let mut check = make("repository", argv);
                    check.name.clone_from(&own.name);
                    check.timeout = own.timeout.min(timeout);
                    check.env.extend(own.env.clone());
                    check
                }
                // A shell line can run anything: only an agent that may run
                // any command may run it.
                CommandLine::Shell(_) if self.mode() == ExecMode::Any => Check {
                    env: environment
                        .clone()
                        .into_iter()
                        .chain(own.env.clone())
                        .collect(),
                    ..own.clone()
                },
                CommandLine::Shell(line) => Check {
                    name: own.name.clone(),
                    run: CommandLine::Refused(format!(
                        "`{line}` is a shell line, which only a kit in `any` mode with an agent \
                         that holds {} may run; write it as a list of arguments",
                        access_capability::EXEC_ANY
                    )),
                    timeout,
                    env: BTreeMap::new(),
                    sidecar: None,
                },
                CommandLine::Refused(_) => own.clone(),
            };
            checks.push(own);
        }
        checks
    }

    /// The requests the proxy served or refused so far.
    pub fn egress_events(&self) -> Vec<EgressEvent> {
        self.egress.as_ref().map(Egress::events).unwrap_or_default()
    }

    /// Secrets the runner must keep out of output: the proxy's credential.
    pub fn credentials(&self) -> Vec<(&'static str, String)> {
        self.egress
            .iter()
            .chain(self.also.iter().filter_map(|other| other.egress.as_ref()))
            .map(|egress| ("MAGENTOS_EGRESS", egress.credential().to_owned()))
            .collect()
    }

    /// A summary of the proxy's refusals, for a check's output.
    pub fn egress_summary(&self) -> Option<String> {
        let refused: Vec<String> = self
            .egress_events()
            .into_iter()
            .filter(|event| !event.allowed)
            .map(|event| {
                format!(
                    "{}:{} ({})",
                    event.host,
                    event.port,
                    event.reason.unwrap_or_default()
                )
            })
            .collect();
        (!refused.is_empty()).then(|| format!("the proxy refused: {}", refused.join(", ")))
    }

    /// The commands of the profile.
    pub fn commands(&self) -> &CommandsSpec {
        &self.profile.commands
    }
}

/// The names of the files at the top of a directory, and the extensions of
/// the files anywhere in it, a few levels down.
pub async fn facts_of(root: &Path) -> (Vec<String>, Vec<String>) {
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut files = BTreeSet::new();
        let mut extensions = BTreeSet::new();
        let mut pending = vec![(root.clone(), 0usize)];
        while let Some((directory, depth)) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                if path.is_dir() {
                    if depth < FACTS_DEPTH && !SKIPPED.contains(&name.as_str()) {
                        pending.push((path, depth + 1));
                    }
                    continue;
                }
                if depth == 0 {
                    files.insert(name.clone());
                }
                if let Some((stem, extension)) = name.rsplit_once('.')
                    && !stem.is_empty()
                {
                    extensions.insert(format!(".{}", extension.to_ascii_lowercase()));
                }
            }
        }
        (
            files.into_iter().collect(),
            extensions.into_iter().collect(),
        )
    })
    .await
    .unwrap_or_default()
}

/// The same facts from the paths of a commit's files, without a checkout.
pub fn facts_from_paths(paths: &[String]) -> (Vec<String>, Vec<String>) {
    let kept = paths.iter().filter(|path| {
        let parts: Vec<&str> = path.split('/').collect();
        let (directories, _) = parts.split_at(parts.len() - 1);
        directories.len() <= FACTS_DEPTH && directories.iter().all(|part| !SKIPPED.contains(part))
    });
    let facts = magentos_domain::catalog::RepoFacts::from_paths(kept.map(String::as_str));
    (
        facts.files.into_iter().collect(),
        facts.extensions.into_iter().collect(),
    )
}
