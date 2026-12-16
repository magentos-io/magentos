//! The run profile: what a run may be and do, resolved once.
//!
//! The scopes (deployment, organisation, project, repository), the task, and
//! the repository's own `.magentos.toml` each say something about a run. This
//! module adds them up. One rule holds for every setting: a level can only
//! narrow what the levels above it allowed, so the answer never depends on
//! which level you read first. Where a repository or task asks for more than
//! the scopes allow, the request is dropped and recorded in
//! [`RunProfile::ignored`].
//!
//! Callers get the same answer everywhere: the runner uses [`permits`] before
//! each command, the planner reads the profile's requirements, and the CLI,
//! the terminal UI, and the web console show [`RunProfile::provenance`] to say
//! which level set what.

use std::collections::{BTreeMap, BTreeSet};

use magentos_contracts::{
    CommandsSpec, ExecMode, ExecVerdict, KitSettings, Limits, PackRef, RepoKitConfig, ResolvedTool,
    RunProfile, ScopeRef, TaskOverrides, ToolRef, ToolSource, access_capability,
};
use thiserror::Error;

use crate::catalog::{Catalog, Pack, RepoFacts};

/// A scope's settings, in the order from the widest scope down.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KitLayer {
    /// The scope.
    pub scope: ScopeRef,
    /// Its settings.
    pub settings: KitSettings,
}

/// Why a profile could not be resolved.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum ProfileError {
    /// The repository names a pack that is not on here.
    #[error("the pack {0} is not enabled for this repository")]
    PackNotActive(String),
    /// A tool the kit needs is not in the registry.
    #[error("the tool {0} is not in the registry")]
    UnknownTool(String),
    /// A scope does not allow a tool the kit needs.
    #[error("the tool {0} is not allowed here")]
    ToolNotAllowed(String),
}

/// What a profile is resolved from.
#[derive(Clone, Copy, Debug)]
pub struct ProfileInput<'a> {
    /// The packs, presets, and tools.
    pub catalog: &'a Catalog,
    /// The scopes' settings, widest first.
    pub layers: &'a [KitLayer],
    /// What is known of the repository's files.
    pub facts: &'a RepoFacts,
    /// What the repository's `.magentos.toml` says.
    pub repo: &'a RepoKitConfig,
    /// What the task narrows.
    pub task: &'a TaskOverrides,
    /// Tools the kit's image already has.
    pub baked: &'a BTreeSet<ToolRef>,
}

fn label(scope: &ScopeRef) -> String {
    match scope.id {
        Some(id) => format!("{} {id}", scope.scope),
        None => scope.scope.to_string(),
    }
}

fn program(argv: &[String]) -> &str {
    let first = argv.first().map_or("", String::as_str);
    let name = first.rsplit(['/', '\\']).next().unwrap_or(first);
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Whether kits are on: the widest scope that sets it decides, and a
/// narrower one can only turn it off.
fn kits_enabled(layers: &[KitLayer]) -> bool {
    layers
        .iter()
        .filter_map(|layer| layer.settings.enabled)
        .reduce(|current, next| current && next)
        .unwrap_or(false)
}

/// Whether a pack is on: the last scope that names it decides, and once a
/// scope turns it off, none below can turn it on. A pack that extends
/// another is on when its parent is, unless named.
fn pack_active(catalog: &Catalog, layers: &[KitLayer], pack: &Pack) -> bool {
    let mut state: Option<bool> = None;
    for layer in layers {
        if let Some(policy) = layer.settings.kits.get(&pack.id) {
            state = match state {
                Some(false) => Some(false),
                _ => Some(policy.enabled),
            };
        }
    }
    match (state, &pack.extends) {
        (Some(state), _) => state,
        (None, Some(parent)) => catalog
            .pack(parent)
            .is_some_and(|parent| pack_active(catalog, layers, parent)),
        (None, None) => false,
    }
}

/// Every pack a repository's files match that the scopes keep on, the main
/// one first: a repository in several languages has several.
pub fn detected_packs<'a>(
    catalog: &'a Catalog,
    layers: &[KitLayer],
    facts: &RepoFacts,
) -> Vec<&'a Pack> {
    let active: BTreeSet<String> = catalog
        .packs()
        .filter(|pack| pack_active(catalog, layers, pack))
        .map(|pack| pack.id.clone())
        .collect();
    catalog.detect_all(facts, Some(&active))
}

/// A value that scopes narrow: the first scope that sets it fixes it, each
/// later one can only take away.
fn first_then_narrow<T: Clone>(
    layers: &[KitLayer],
    pick: impl Fn(&KitSettings) -> Option<T>,
    narrow: impl Fn(T, T) -> T,
    key: &str,
    provenance: &mut BTreeMap<String, String>,
) -> Option<T> {
    let mut current: Option<T> = None;
    for layer in layers {
        if let Some(value) = pick(&layer.settings) {
            current = Some(match current {
                None => value,
                Some(current) => narrow(current, value),
            });
            provenance.insert(key.to_owned(), label(&layer.scope));
        }
    }
    current
}

fn intersect(a: BTreeSet<String>, b: BTreeSet<String>) -> BTreeSet<String> {
    a.intersection(&b).cloned().collect()
}

fn tool_allowed(allowed: &BTreeSet<String>, tool: &ToolRef) -> bool {
    allowed.contains(&tool.name) || allowed.contains(&format!("{}@{}", tool.name, tool.version))
}

/// Resolves the profile of a run.
pub fn resolve(input: &ProfileInput<'_>) -> Result<RunProfile, ProfileError> {
    let ProfileInput {
        catalog,
        layers,
        facts,
        repo,
        task,
        baked,
    } = *input;
    let mut provenance = BTreeMap::new();
    let mut ignored = Vec::new();
    let enabled = kits_enabled(layers);
    let mut profile = RunProfile {
        kits_enabled: enabled,
        ..RunProfile::default()
    };
    if !enabled {
        profile.limits = Limits::DEFAULT;
        if let Some(commands) = &repo.commands {
            profile.commands = commands.clone();
        }
        return Ok(profile);
    }
    let active: BTreeSet<String> = catalog
        .packs()
        .filter(|pack| pack_active(catalog, layers, pack))
        .map(|pack| pack.id.clone())
        .collect();
    let pack = match &repo.pack {
        Some(id) => {
            if !active.contains(id) {
                return Err(ProfileError::PackNotActive(id.clone()));
            }
            catalog.pack(id)
        }
        None => catalog.detect(facts, Some(&active)),
    };
    let Some(pack) = pack else {
        profile.limits = Limits::DEFAULT;
        if let Some(commands) = &repo.commands {
            profile.commands = commands.clone();
        }
        return Ok(profile);
    };
    provenance.insert(
        "pack".into(),
        format!("detected by {}", pack.origin.as_str()),
    );

    // The command mode: the first scope that sets it fixes it, the rest, the
    // repository, and the task only lower it.
    let scope_mode = first_then_narrow(
        layers,
        |settings| settings.exec_mode,
        Ord::min,
        "exec_mode",
        &mut provenance,
    );
    let mut mode = scope_mode.unwrap_or(ExecMode::Preset);
    for (who, asked) in [("repository", repo.exec_mode), ("task", task.exec_mode)] {
        if let Some(asked) = asked {
            if asked > mode {
                ignored.push(format!(
                    "{who} asked for exec_mode {}, the scopes allow {}",
                    asked.as_str(),
                    mode.as_str()
                ));
            } else if asked < mode {
                mode = asked;
                provenance.insert("exec_mode".into(), who.to_owned());
            }
        }
    }

    // Presets: those of the pack, as far as every scope's policy keeps them.
    let mut presets: BTreeSet<String> = pack.network.presets.iter().cloned().collect();
    for layer in layers {
        if let Some(policy) = layer.settings.kits.get(&pack.id)
            && let Some(kept) = &policy.presets
        {
            presets = intersect(presets, kept.clone());
            provenance.insert("presets".into(), label(&layer.scope));
        }
    }
    let mut hosts = catalog.hosts_of(presets.iter());
    if let Some(ceiling) = first_then_narrow(
        layers,
        |settings| settings.network_hosts.clone(),
        intersect,
        "network_hosts",
        &mut provenance,
    ) {
        hosts = intersect(hosts, ceiling);
    }
    for (who, asked) in [
        ("repository", repo.network_hosts.as_ref()),
        ("task", task.network_hosts.as_ref()),
    ] {
        if let Some(asked) = asked {
            let extra: Vec<&String> = asked.difference(&hosts).collect();
            if !extra.is_empty() {
                ignored.push(format!(
                    "{who} asked for hosts the scopes do not allow: {}",
                    extra
                        .iter()
                        .map(|host| host.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            hosts = intersect(hosts, asked.clone());
            provenance.insert("network_hosts".into(), who.to_owned());
        }
    }

    // Limits: the first scope that sets one fixes it, the rest only lower it,
    // and what none sets is the default.
    let mut limits = Limits::default();
    for layer in layers {
        let before = limits;
        limits = limits.narrow(layer.settings.limits);
        if limits != before {
            provenance.insert("limits".into(), label(&layer.scope));
        }
    }
    let fill = |value: Option<u64>, default: Option<u64>| value.or(default);
    limits = Limits {
        memory_mib: fill(limits.memory_mib, Limits::DEFAULT.memory_mib),
        cpu_millis: fill(limits.cpu_millis, Limits::DEFAULT.cpu_millis),
        timeout_seconds: fill(limits.timeout_seconds, Limits::DEFAULT.timeout_seconds),
        processes: fill(limits.processes, Limits::DEFAULT.processes),
    };
    for (who, asked) in [("repository", repo.limits), ("task", task.limits)] {
        let narrowed = limits.narrow(asked);
        let raised = [
            (asked.memory_mib, limits.memory_mib),
            (asked.cpu_millis, limits.cpu_millis),
            (asked.timeout_seconds, limits.timeout_seconds),
            (asked.processes, limits.processes),
        ]
        .iter()
        .any(|(asked, allowed)| matches!((asked, allowed), (Some(a), Some(b)) if a > b));
        if raised {
            ignored.push(format!(
                "{who} asked for higher limits than the scopes allow"
            ));
        }
        if narrowed != limits {
            provenance.insert("limits".into(), who.to_owned());
        }
        limits = narrowed;
    }

    // Programs `allowlist` mode accepts: the pack's own, and those scopes list.
    let mut programs: BTreeSet<String> = pack
        .commands
        .all()
        .map(|argv| program(argv).to_owned())
        .collect();
    if let Some(listed) = first_then_narrow(
        layers,
        |settings| settings.exec_allow.clone(),
        intersect,
        "exec_allow",
        &mut provenance,
    ) {
        programs.extend(listed);
    }

    // Commands: the pack's, with the repository's own in place of a phase it
    // states. Unless any command may run, only the programs the kit already
    // allows are kept.
    let mut commands = pack.commands.clone();
    if let Some(own) = &repo.commands {
        let keep = |list: &[Vec<String>], ignored: &mut Vec<String>| -> Vec<Vec<String>> {
            list.iter()
                .filter(|argv| {
                    let fine = mode == ExecMode::Any || programs.contains(program(argv));
                    if !fine {
                        ignored.push(format!(
                            "the repository's command {} is not a program the kit allows",
                            program(argv)
                        ));
                    }
                    fine
                })
                .cloned()
                .collect()
        };
        let build = keep(&own.build, &mut ignored);
        let test = keep(&own.test, &mut ignored);
        let lint = keep(&own.lint, &mut ignored);
        let setup: Vec<_> = own
            .setup
            .iter()
            .filter(|step| mode == ExecMode::Any || programs.contains(program(&step.argv)))
            .cloned()
            .collect();
        if !own.build.is_empty() {
            commands.build = build;
        }
        if !own.test.is_empty() {
            commands.test = test;
        }
        if !own.lint.is_empty() {
            commands.lint = lint;
        }
        if !own.setup.is_empty() {
            commands.setup = setup;
        }
        provenance.insert("commands".into(), "repository .magentos.toml".into());
    }

    // Tools: the pack's and the scopes' additions, each in the registry and
    // allowed by every scope that lists tools.
    let allowed_tools = first_then_narrow(
        layers,
        |settings| settings.tools.clone(),
        intersect,
        "tools",
        &mut provenance,
    );
    let mut wanted: BTreeSet<ToolRef> = pack.image.tools.iter().cloned().collect();
    let mut apt: BTreeSet<String> = pack.image.apt.iter().cloned().collect();
    let mut env = pack.image.env.clone();
    for layer in layers {
        wanted.extend(layer.settings.image.tools.iter().cloned());
        apt.extend(layer.settings.image.apt.iter().cloned());
        env.extend(layer.settings.image.env.clone());
    }
    let mut tools = Vec::new();
    for tool in wanted {
        if catalog.tool(&tool.name, &tool.version).is_none() {
            return Err(ProfileError::UnknownTool(format!(
                "{}@{}",
                tool.name, tool.version
            )));
        }
        if let Some(allowed) = &allowed_tools
            && !tool_allowed(allowed, &tool)
        {
            return Err(ProfileError::ToolNotAllowed(format!(
                "{}@{}",
                tool.name, tool.version
            )));
        }
        let source = if baked.contains(&tool) {
            ToolSource::Image
        } else {
            ToolSource::Cache
        };
        tools.push(ResolvedTool { tool, source });
    }

    profile.pack = Some(PackRef {
        id: pack.id.clone(),
        version: pack.version.clone(),
    });
    profile.commands = commands;
    profile.requires = pack.requires.clone();
    profile.exec_mode = mode;
    profile.exec_programs = programs;
    profile.network_hosts = hosts;
    profile.presets = presets.into_iter().collect();
    profile.tools = tools;
    profile.limits = limits;
    profile.image_base = pack.image.base.clone();
    profile.image_apt = apt;
    profile.env = env;
    profile.results = pack.results.clone();
    profile.provenance = provenance;
    profile.ignored = ignored;
    Ok(profile)
}

/// The command mode an agent actually has: the profile's, and `any` only for
/// an agent that holds `io.magentos.exec.any`.
pub fn mode_for(profile: &RunProfile, has_exec_any: bool) -> ExecMode {
    match profile.exec_mode {
        ExecMode::Any if !has_exec_any => ExecMode::Allowlist,
        mode => mode,
    }
}

/// May this command run under `profile`?
pub fn permits(profile: &RunProfile, argv: &[String], has_exec_any: bool) -> ExecVerdict {
    let Some(first) = argv.first() else {
        return ExecVerdict::Deny {
            reason: "the command is empty".into(),
            request: None,
        };
    };
    if argv.iter().any(|word| word.contains(['\0', '\n', '\r'])) {
        return ExecVerdict::Deny {
            reason: "a command word holds a control character".into(),
            request: None,
        };
    }
    let mode = mode_for(profile, has_exec_any);
    let allowed = match mode {
        ExecMode::Any => true,
        ExecMode::Allowlist => profile.exec_programs.contains(program(argv)),
        ExecMode::Preset => profile.commands.all().any(|command| command == argv),
    };
    if allowed {
        return ExecVerdict::Allow;
    }
    let wider = match (mode, profile.exec_mode) {
        (ExecMode::Allowlist, ExecMode::Any) => Some(access_capability::EXEC_ANY.to_owned()),
        _ => None,
    };
    ExecVerdict::Deny {
        reason: match mode {
            ExecMode::Preset => {
                format!("{first} is not one of the kit's commands; the scopes allow only those")
            }
            ExecMode::Allowlist => format!(
                "{first} is not a program the kit allows; the scopes allow {}",
                profile
                    .exec_programs
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExecMode::Any => String::new(),
        },
        request: wider,
    }
}

/// The hosts a sandbox may reach: the profile's, and only those a grant of
/// `io.magentos.exec.network` names. With no grant, none.
pub fn network_for(profile: &RunProfile, granted: Option<&BTreeSet<String>>) -> BTreeSet<String> {
    match granted {
        Some(granted) => profile
            .network_hosts
            .intersection(granted)
            .cloned()
            .collect(),
        None => BTreeSet::new(),
    }
}

/// The commands of `spec` that run, in order: setup, build, test, lint, with
/// the setup steps whose file is missing left out.
pub fn plan<'a>(
    spec: &'a CommandsSpec,
    exists: impl Fn(&str) -> bool,
) -> Vec<(&'static str, &'a [String])> {
    let mut steps: Vec<(&'static str, &'a [String])> = Vec::new();
    for step in &spec.setup {
        if step.when_file.as_deref().is_none_or(&exists) {
            steps.push(("setup", step.argv.as_slice()));
        }
    }
    steps.extend(spec.build.iter().map(|argv| ("build", argv.as_slice())));
    steps.extend(spec.test.iter().map(|argv| ("test", argv.as_slice())));
    steps.extend(spec.lint.iter().map(|argv| ("lint", argv.as_slice())));
    steps
}

/// Whether `new`, the settings of a scope below `parents`, only narrows what
/// they allow. A scope that sets what no scope above sets is the first to set
/// it and is free, within what is valid.
pub fn check_narrowing(
    catalog: &Catalog,
    parents: &[KitLayer],
    new: &KitSettings,
) -> Result<(), String> {
    if new.enabled == Some(true)
        && parents
            .iter()
            .filter_map(|layer| layer.settings.enabled)
            .any(|enabled| !enabled)
    {
        return Err("kits are off in a scope above, and no scope below turns them on".into());
    }
    for (id, policy) in &new.kits {
        let Some(pack) = catalog.pack(id) else {
            return Err(format!("{id} is not a pack of this deployment"));
        };
        let mut blocked = false;
        let mut allowed_presets: Option<BTreeSet<String>> = None;
        for layer in parents {
            if let Some(above) = layer.settings.kits.get(id) {
                blocked |= !above.enabled;
                if let Some(presets) = &above.presets {
                    allowed_presets = Some(match allowed_presets {
                        Some(current) => intersect(current, presets.clone()),
                        None => presets.clone(),
                    });
                }
            }
        }
        if policy.enabled && blocked {
            return Err(format!(
                "{id} is off in a scope above, and no scope below turns it on"
            ));
        }
        if let Some(presets) = &policy.presets {
            let base: BTreeSet<String> =
                allowed_presets.unwrap_or_else(|| pack.network.presets.iter().cloned().collect());
            if let Some(extra) = presets.iter().find(|preset| !base.contains(*preset)) {
                return Err(format!(
                    "{id}: the preset {extra} is not one the scopes above allow"
                ));
            }
        }
    }
    let parent_mode = parents
        .iter()
        .filter_map(|layer| layer.settings.exec_mode)
        .reduce(Ord::min);
    if let (Some(parent), Some(new)) = (parent_mode, new.exec_mode)
        && new > parent
    {
        return Err(format!(
            "exec_mode {} is wider than the {} the scopes above allow",
            new.as_str(),
            parent.as_str()
        ));
    }
    let subset = |name: &str,
                  pick: &dyn Fn(&KitSettings) -> Option<&BTreeSet<String>>,
                  new: Option<&BTreeSet<String>>|
     -> Result<(), String> {
        let parent = parents
            .iter()
            .filter_map(|layer| pick(&layer.settings))
            .cloned()
            .reduce(intersect);
        if let (Some(parent), Some(new)) = (parent, new)
            && let Some(extra) = new.iter().find(|item| !parent.contains(*item))
        {
            return Err(format!("{name} {extra} is not allowed by the scopes above"));
        }
        Ok(())
    };
    subset(
        "host",
        &|settings| settings.network_hosts.as_ref(),
        new.network_hosts.as_ref(),
    )?;
    subset(
        "program",
        &|settings| settings.exec_allow.as_ref(),
        new.exec_allow.as_ref(),
    )?;
    subset(
        "tool",
        &|settings| settings.tools.as_ref(),
        new.tools.as_ref(),
    )?;
    if let Some(hosts) = &new.network_hosts
        && let Some(bad) = hosts.iter().find(|host| {
            host.is_empty()
                || !host
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        })
    {
        return Err(format!("{bad:?} is not an exact host name"));
    }
    let parent_limits = parents.iter().fold(Limits::default(), |limits, layer| {
        limits.narrow(layer.settings.limits)
    });
    for (name, asked, allowed) in [
        (
            "memory_mib",
            new.limits.memory_mib,
            parent_limits.memory_mib,
        ),
        (
            "cpu_millis",
            new.limits.cpu_millis,
            parent_limits.cpu_millis,
        ),
        (
            "timeout_seconds",
            new.limits.timeout_seconds,
            parent_limits.timeout_seconds,
        ),
        ("processes", new.limits.processes, parent_limits.processes),
    ] {
        if let (Some(asked), Some(allowed)) = (asked, allowed)
            && asked > allowed
        {
            return Err(format!(
                "{name} {asked} is above the {allowed} the scopes above allow"
            ));
        }
    }
    for tool in &new.image.tools {
        if catalog.tool(&tool.name, &tool.version).is_none() {
            return Err(format!(
                "the tool {}@{} is not in the registry",
                tool.name, tool.version
            ));
        }
    }
    for key in new.image.env.keys() {
        if key.starts_with("MAGENTOS_") {
            return Err(format!("{key} belongs to the runner"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::catalog::Source;
    use magentos_contracts::{ImageAdditions, KitPolicy, Limits, ToolRef, ToolSource};
    use uuid::Uuid;

    use super::*;

    const RUST: &str = "io.magentos.lang.rust";

    fn layer(scope: ScopeRef, settings: KitSettings) -> KitLayer {
        KitLayer { scope, settings }
    }

    fn on(pack: &str) -> KitSettings {
        KitSettings {
            enabled: Some(true),
            kits: [(
                pack.to_owned(),
                KitPolicy {
                    enabled: true,
                    presets: None,
                },
            )]
            .into(),
            ..KitSettings::default()
        }
    }

    fn rust_facts() -> RepoFacts {
        RepoFacts {
            files: ["Cargo.toml".to_owned()].into(),
            extensions: [".rs".to_owned()].into(),
        }
    }

    fn profile(
        layers: &[KitLayer],
        repo: &RepoKitConfig,
        task: &TaskOverrides,
    ) -> Result<RunProfile, ProfileError> {
        resolve(&ProfileInput {
            catalog: &Catalog::built_in(),
            layers,
            facts: &rust_facts(),
            repo,
            task,
            baked: &BTreeSet::new(),
        })
    }

    fn quick(layers: &[KitLayer]) -> RunProfile {
        profile(layers, &RepoKitConfig::default(), &TaskOverrides::default()).unwrap()
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn with_kits_off_nothing_is_resolved_and_the_repository_runs_as_before() {
        let (org, project) = (
            ScopeRef::organization(Uuid::new_v4()),
            ScopeRef::project(Uuid::new_v4()),
        );
        let off = quick(&[layer(org, KitSettings::default())]);
        assert!(!off.kits_enabled);
        assert!(off.pack.is_none());

        let turned_off_below = quick(&[
            layer(org, on(RUST)),
            layer(
                project,
                KitSettings {
                    enabled: Some(false),
                    ..KitSettings::default()
                },
            ),
        ]);
        assert!(
            !turned_off_below.kits_enabled,
            "a narrower scope can turn kits off"
        );

        let turned_on_below = quick(&[
            layer(
                org,
                KitSettings {
                    enabled: Some(false),
                    ..KitSettings::default()
                },
            ),
            layer(project, on(RUST)),
        ]);
        assert!(!turned_on_below.kits_enabled, "but not on again");

        let own = RepoKitConfig {
            commands: Some(CommandsSpec {
                build: vec![argv(&["make"])],
                ..CommandsSpec::default()
            }),
            ..RepoKitConfig::default()
        };
        let kept = profile(&[], &own, &TaskOverrides::default()).unwrap();
        assert_eq!(kept.commands.build, [argv(&["make"])]);
    }

    #[test]
    fn a_pack_is_found_by_detection_and_only_when_a_scope_enabled_it() {
        let org = ScopeRef::organization(Uuid::new_v4());
        let resolved = quick(&[layer(org, on(RUST))]);
        assert_eq!(resolved.pack.as_ref().unwrap().id, RUST);
        assert!(resolved.commands.test.contains(&argv(&["cargo", "test"])));
        assert_eq!(
            resolved.requires.get("rust").map(String::as_str),
            Some(">=1.85")
        );

        let other_pack_only = quick(&[layer(org, on("io.magentos.lang.go"))]);
        assert!(
            other_pack_only.pack.is_none(),
            "the repository is Rust and only Go is on"
        );

        let blocked = quick(&[
            layer(org, on(RUST)),
            layer(
                ScopeRef::project(Uuid::new_v4()),
                KitSettings {
                    kits: [(
                        RUST.to_owned(),
                        KitPolicy {
                            enabled: false,
                            presets: None,
                        },
                    )]
                    .into(),
                    ..KitSettings::default()
                },
            ),
        ]);
        assert!(blocked.pack.is_none(), "a project turned the pack off");

        let mut ceiling = on(RUST);
        ceiling.kits.get_mut(RUST).unwrap().enabled = false;
        let reenabled = quick(&[
            layer(org, ceiling),
            layer(ScopeRef::project(Uuid::new_v4()), on(RUST)),
        ]);
        assert!(reenabled.pack.is_none(), "off above is a ceiling");
    }

    #[test]
    fn naming_a_pack_that_is_not_on_is_an_error() {
        let repo = RepoKitConfig {
            pack: Some("io.magentos.lang.go".to_owned()),
            ..RepoKitConfig::default()
        };
        let layers = [layer(ScopeRef::DEPLOYMENT, on(RUST))];

        assert_eq!(
            profile(&layers, &repo, &TaskOverrides::default()),
            Err(ProfileError::PackNotActive(
                "io.magentos.lang.go".to_owned()
            ))
        );
    }

    #[test]
    fn the_command_mode_is_fixed_by_the_first_scope_and_only_lowered_after() {
        let (org, project) = (
            ScopeRef::organization(Uuid::new_v4()),
            ScopeRef::project(Uuid::new_v4()),
        );
        let mode = |mode| KitSettings {
            exec_mode: Some(mode),
            ..on(RUST)
        };

        assert_eq!(quick(&[layer(org, on(RUST))]).exec_mode, ExecMode::Preset);
        assert_eq!(
            quick(&[layer(org, mode(ExecMode::Any))]).exec_mode,
            ExecMode::Any
        );
        assert_eq!(
            quick(&[
                layer(org, mode(ExecMode::Allowlist)),
                layer(project, mode(ExecMode::Any))
            ])
            .exec_mode,
            ExecMode::Allowlist,
            "a project cannot widen"
        );
        assert_eq!(
            quick(&[
                layer(org, mode(ExecMode::Any)),
                layer(project, mode(ExecMode::Preset))
            ])
            .exec_mode,
            ExecMode::Preset
        );
    }

    #[test]
    fn a_repository_or_task_that_asks_for_more_is_ignored_and_told_so() {
        let org = ScopeRef::organization(Uuid::new_v4());
        let layers = [layer(
            org,
            KitSettings {
                exec_mode: Some(ExecMode::Allowlist),
                limits: Limits {
                    memory_mib: Some(1024),
                    ..Limits::default()
                },
                ..on(RUST)
            },
        )];
        let repo = RepoKitConfig {
            exec_mode: Some(ExecMode::Any),
            network_hosts: Some(["evil.example".to_owned()].into()),
            limits: Limits {
                memory_mib: Some(99_999),
                ..Limits::default()
            },
            ..RepoKitConfig::default()
        };
        let task = TaskOverrides {
            exec_mode: Some(ExecMode::Preset),
            limits: Limits {
                memory_mib: Some(512),
                ..Limits::default()
            },
            ..TaskOverrides::default()
        };

        let resolved = profile(&layers, &repo, &task).unwrap();

        assert_eq!(resolved.exec_mode, ExecMode::Preset, "the task narrowed it");
        assert_eq!(resolved.limits.memory_mib, Some(512));
        assert!(!resolved.network_hosts.contains("evil.example"));
        assert_eq!(resolved.ignored.len(), 3, "{:?}", resolved.ignored);
        assert_eq!(
            resolved.provenance.get("exec_mode").map(String::as_str),
            Some("task")
        );
    }

    #[test]
    fn hosts_are_the_presets_narrowed_by_every_scope() {
        let (org, project) = (
            ScopeRef::organization(Uuid::new_v4()),
            ScopeRef::project(Uuid::new_v4()),
        );
        let all = quick(&[layer(org, on(RUST))]);
        assert!(
            all.network_hosts.contains("crates.io")
                && all.network_hosts.contains("static.crates.io")
        );

        let narrowed = quick(&[
            layer(
                org,
                KitSettings {
                    network_hosts: Some(["crates.io".to_owned(), "other.org".to_owned()].into()),
                    ..on(RUST)
                },
            ),
            layer(
                project,
                KitSettings {
                    network_hosts: Some(["crates.io".to_owned()].into()),
                    ..KitSettings::default()
                },
            ),
        ]);
        assert_eq!(
            narrowed.network_hosts,
            ["crates.io".to_owned()].into(),
            "other.org is not a rust host"
        );

        let no_presets = quick(&[layer(
            org,
            KitSettings {
                kits: [(
                    RUST.to_owned(),
                    KitPolicy {
                        enabled: true,
                        presets: Some(BTreeSet::new()),
                    },
                )]
                .into(),
                ..on(RUST)
            },
        )]);
        assert!(no_presets.network_hosts.is_empty());
    }

    #[test]
    fn the_repositorys_own_commands_keep_only_programs_the_kit_allows() {
        let layers = [layer(ScopeRef::DEPLOYMENT, on(RUST))];
        let repo = RepoKitConfig {
            commands: Some(CommandsSpec {
                test: vec![
                    argv(&["cargo", "nextest", "run"]),
                    argv(&["curl", "https://x.example"]),
                ],
                ..CommandsSpec::default()
            }),
            ..RepoKitConfig::default()
        };

        let resolved = profile(&layers, &repo, &TaskOverrides::default()).unwrap();

        assert_eq!(resolved.commands.test, [argv(&["cargo", "nextest", "run"])]);
        assert!(resolved.ignored.iter().any(|note| note.contains("curl")));
        assert_eq!(
            resolved.commands.build,
            [argv(&["cargo", "build", "--all-targets"])],
            "a phase the repository does not state stays the kit's"
        );
    }

    #[test]
    fn a_command_is_checked_against_the_mode() {
        let resolved = quick(&[layer(ScopeRef::DEPLOYMENT, on(RUST))]);
        assert!(permits(&resolved, &argv(&["cargo", "test"]), false).allowed());
        assert!(
            !permits(&resolved, &argv(&["cargo", "test", "--release"]), false).allowed(),
            "preset means as written"
        );
        assert!(!permits(&resolved, &argv(&["curl", "x"]), false).allowed());
        assert!(!permits(&resolved, &[], false).allowed());
        assert!(!permits(&resolved, &argv(&["cargo", "te\nst"]), false).allowed());

        let allowlist = quick(&[layer(
            ScopeRef::DEPLOYMENT,
            KitSettings {
                exec_mode: Some(ExecMode::Allowlist),
                ..on(RUST)
            },
        )]);
        assert!(permits(&allowlist, &argv(&["cargo", "tree"]), false).allowed());
        let refused = permits(&allowlist, &argv(&["curl", "x"]), false);
        assert!(!refused.allowed());

        let any = quick(&[layer(
            ScopeRef::DEPLOYMENT,
            KitSettings {
                exec_mode: Some(ExecMode::Any),
                ..on(RUST)
            },
        )]);
        assert!(
            !permits(&any, &argv(&["curl", "x"]), false).allowed(),
            "any needs io.magentos.exec.any"
        );
        match permits(&any, &argv(&["curl", "x"]), false) {
            ExecVerdict::Deny { request, .. } => {
                assert_eq!(request.as_deref(), Some("io.magentos.exec.any"));
            }
            ExecVerdict::Allow => panic!("allowed"),
        }
        assert!(permits(&any, &argv(&["curl", "x"]), true).allowed());
        assert_eq!(mode_for(&any, false), ExecMode::Allowlist);
    }

    #[test]
    fn the_network_is_what_the_kit_allows_and_a_grant_names() {
        let resolved = quick(&[layer(ScopeRef::DEPLOYMENT, on(RUST))]);
        let granted: BTreeSet<String> = ["crates.io".to_owned(), "evil.example".to_owned()].into();

        assert_eq!(
            network_for(&resolved, None),
            BTreeSet::new(),
            "no grant, no network"
        );
        assert_eq!(
            network_for(&resolved, Some(&granted)),
            ["crates.io".to_owned()].into()
        );
    }

    #[test]
    fn tools_must_be_in_the_registry_and_allowed_and_come_from_the_image_when_baked() {
        let sum = "b".repeat(64);
        let doc = format!(
            "[[tools]]\nname = \"nextest\"\nversion = \"0.9.0\"\n[[tools.downloads]]\nplatform = \"linux-x86_64\"\nurl = \"https://example.com/nextest\"\nsha256 = \"{sum}\"\n"
        );
        let catalog = Catalog::built_in()
            .extend(&[Source {
                name: "t.toml",
                text: &doc,
                origin: crate::catalog::Origin::Operator,
            }])
            .unwrap();
        let tool = ToolRef {
            name: "nextest".to_owned(),
            version: "0.9.0".to_owned(),
        };
        let settings = |allowed: Option<BTreeSet<String>>| KitSettings {
            tools: allowed,
            image: ImageAdditions {
                tools: [tool.clone()].into(),
                ..ImageAdditions::default()
            },
            ..on(RUST)
        };
        let run = |settings: KitSettings, baked: &BTreeSet<ToolRef>| {
            resolve(&ProfileInput {
                catalog: &catalog,
                layers: &[layer(ScopeRef::DEPLOYMENT, settings)],
                facts: &rust_facts(),
                repo: &RepoKitConfig::default(),
                task: &TaskOverrides::default(),
                baked,
            })
        };

        let installed = run(settings(None), &BTreeSet::new()).unwrap();
        assert_eq!(installed.tools[0].source, ToolSource::Cache);
        let baked = run(settings(None), &[tool.clone()].into()).unwrap();
        assert_eq!(baked.tools[0].source, ToolSource::Image);
        assert_eq!(
            run(
                settings(Some(["other".to_owned()].into())),
                &BTreeSet::new()
            ),
            Err(ProfileError::ToolNotAllowed("nextest@0.9.0".to_owned()))
        );
        assert!(
            run(
                settings(Some(["nextest@0.9.0".to_owned()].into())),
                &BTreeSet::new()
            )
            .is_ok()
        );
        let missing = KitSettings {
            image: ImageAdditions {
                tools: [ToolRef {
                    name: "ghost".to_owned(),
                    version: "1".to_owned(),
                }]
                .into(),
                ..ImageAdditions::default()
            },
            ..on(RUST)
        };
        assert_eq!(
            run(missing, &BTreeSet::new()),
            Err(ProfileError::UnknownTool("ghost@1".to_owned()))
        );
    }

    #[test]
    fn plan_skips_setup_steps_whose_file_is_missing() {
        let spec = CommandsSpec {
            setup: vec![
                magentos_contracts::SetupStep {
                    when_file: Some("a.txt".to_owned()),
                    argv: argv(&["one"]),
                },
                magentos_contracts::SetupStep {
                    when_file: None,
                    argv: argv(&["two"]),
                },
            ],
            build: vec![argv(&["b"])],
            ..CommandsSpec::default()
        };

        let steps = plan(&spec, |file| file == "nothing");
        assert_eq!(
            steps
                .iter()
                .map(|(phase, argv)| (*phase, argv[0].as_str()))
                .collect::<Vec<_>>(),
            [("setup", "two"), ("build", "b")]
        );
        assert_eq!(plan(&spec, |_| true).len(), 3);
    }

    #[test]
    fn a_scope_cannot_set_what_would_widen_the_scopes_above() {
        let catalog = Catalog::built_in();
        let above = [layer(
            ScopeRef::organization(Uuid::new_v4()),
            KitSettings {
                exec_mode: Some(ExecMode::Allowlist),
                network_hosts: Some(["crates.io".to_owned()].into()),
                limits: Limits {
                    memory_mib: Some(1024),
                    ..Limits::default()
                },
                ..on(RUST)
            },
        )];
        let check = |new: KitSettings| check_narrowing(&catalog, &above, &new);

        assert!(check(KitSettings::default()).is_ok());
        assert!(
            check(KitSettings {
                exec_mode: Some(ExecMode::Preset),
                ..KitSettings::default()
            })
            .is_ok()
        );
        assert!(
            check(KitSettings {
                exec_mode: Some(ExecMode::Any),
                ..KitSettings::default()
            })
            .unwrap_err()
            .contains("wider")
        );
        assert!(
            check(KitSettings {
                network_hosts: Some(["evil.example".to_owned()].into()),
                ..KitSettings::default()
            })
            .is_err()
        );
        assert!(
            check(KitSettings {
                limits: Limits {
                    memory_mib: Some(4096),
                    ..Limits::default()
                },
                ..KitSettings::default()
            })
            .is_err()
        );
        assert!(
            check(KitSettings {
                enabled: Some(true),
                ..KitSettings::default()
            })
            .is_ok()
        );
        assert!(
            check(KitSettings {
                kits: [(
                    "io.magentos.lang.nonesuch".to_owned(),
                    KitPolicy {
                        enabled: true,
                        presets: None
                    }
                )]
                .into(),
                ..KitSettings::default()
            })
            .is_err()
        );
        assert!(
            check(KitSettings {
                kits: [(
                    RUST.to_owned(),
                    KitPolicy {
                        enabled: true,
                        presets: Some(["python-packages".to_owned()].into())
                    }
                )]
                .into(),
                ..KitSettings::default()
            })
            .is_err()
        );
        assert!(
            check(KitSettings {
                image: ImageAdditions {
                    env: [("MAGENTOS_X".to_owned(), "1".to_owned())].into(),
                    ..ImageAdditions::default()
                },
                ..KitSettings::default()
            })
            .is_err()
        );

        let off_above = [layer(
            ScopeRef::organization(Uuid::new_v4()),
            KitSettings {
                enabled: Some(false),
                ..KitSettings::default()
            },
        )];
        assert!(
            check_narrowing(&catalog, &off_above, &on(RUST)).is_err(),
            "kits are off above"
        );
    }
}
