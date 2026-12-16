//! `magentos kits`: language packs, and what each scope allows of them (see
//! docs/KITS.md and docs/PACKS.md).
//!
//! The rules are the API's and the domain's. `packs validate` and
//! `packs detect` run the domain's own code on local files, so an author can
//! try a pack before installing it.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{ExecMode, KitPolicy, KitSettings, ProfileRequest, SetKitSettingsRequest};
use magentos_domain::catalog::{Catalog, Origin, RepoFacts, Source};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, commands::access::ScopeArgs, error::CliError};

/// Kits, packs, and the scopes' settings for them.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List the packs, presets, and tools the deployment knows.
    Catalog,
    /// Language packs.
    #[command(subcommand)]
    Packs(PacksCommand),
    /// A scope's kit settings.
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// The settings of a scope and of every scope above it.
    Layers(ScopeOnly),
    /// What a run in a repository would be, and whether a command would run.
    Profile(ProfileArgs),
    /// Images of kits: render, request, and build.
    #[command(subcommand)]
    Image(ImageCommand),
}

/// Images of kits.
#[derive(Subcommand)]
pub(crate) enum ImageCommand {
    /// Ask for an image of a pack, rendered from a scope's settings
    /// (needs io.magentos.kit.image.build there).
    Request {
        /// The pack.
        pack: String,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Stable key used to safely retry this mutation.
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// List the images of a scope and the scopes above it.
    List(ScopeOnly),
    /// Show one image build, its Dockerfile included.
    Show { image_id: Uuid },
    /// Claim and build the next image of this agent's project, as the agent
    /// whose token this is (needs io.magentos.kit.image.build).
    #[cfg(feature = "runner")]
    Build {
        /// A registry to push the image to; it stays local when absent.
        #[arg(long)]
        registry: Option<String>,
    },
}

/// Language packs.
#[derive(Subcommand)]
pub(crate) enum PacksCommand {
    /// List the packs.
    List,
    /// Read the operator's pack documents again (administrators).
    Reload,
    /// Check a pack document offline, with the rules the server applies.
    Validate {
        /// The TOML file.
        file: PathBuf,
    },
    /// Say which pack a directory would match, offline.
    Detect {
        /// The directory; the current one when absent.
        path: Option<PathBuf>,
        /// More pack documents to consider, besides the built-in ones.
        #[arg(long = "pack")]
        packs: Vec<PathBuf>,
    },
}

/// A scope.
#[derive(ClapArgs)]
pub(crate) struct ScopeOnly {
    #[command(flatten)]
    scope: ScopeArgs,
}

/// A scope's settings.
#[derive(Subcommand)]
pub(crate) enum SettingsCommand {
    /// Show a scope's latest settings, or none as version 0.
    Get(ScopeOnly),
    /// Change a scope's settings; what you do not name stays as it is.
    Set(Box<SetArgs>),
}

/// Arguments for changing settings.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Replace the settings with this JSON file instead of editing them.
    #[arg(long, conflicts_with_all = [
        "enable", "disable", "kit", "no_kit", "exec_mode", "network_host", "memory_mib",
        "cpu_millis", "timeout", "processes"
    ])]
    file: Option<PathBuf>,
    /// Turn kits on at this scope and below.
    #[arg(long, conflicts_with = "disable")]
    enable: bool,
    /// Turn kits off at this scope and below.
    #[arg(long)]
    disable: bool,
    /// Turn a pack on, by identifier; repeat for several.
    #[arg(long = "kit", value_name = "PACK")]
    kit: Vec<String>,
    /// Turn a pack off here and below, a ceiling no scope below can lift.
    #[arg(long = "no-kit", value_name = "PACK")]
    no_kit: Vec<String>,
    /// The widest command mode: preset, allowlist, or any.
    #[arg(long)]
    exec_mode: Option<String>,
    /// A host a sandbox may reach; repeat for several. Replaces the list.
    #[arg(long = "network-host", value_name = "HOST")]
    network_host: Vec<String>,
    /// Memory limit in mebibytes.
    #[arg(long)]
    memory_mib: Option<u64>,
    /// CPU limit in thousandths of a core.
    #[arg(long)]
    cpu_millis: Option<u64>,
    /// The longest one command runs, such as `30m`.
    #[arg(long)]
    timeout: Option<String>,
    /// How many processes a sandbox may have.
    #[arg(long)]
    processes: Option<u64>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for `profile`.
#[derive(ClapArgs)]
pub(crate) struct ProfileArgs {
    /// The repository.
    #[arg(long)]
    repository: Uuid,
    /// A local directory whose files are used to detect the language; the
    /// current directory when absent.
    #[arg(long)]
    path: Option<PathBuf>,
    /// A command to check against the profile, as one word per argument.
    #[arg(long, num_args = 1.., value_name = "WORD")]
    check: Vec<String>,
    /// Check as an agent that holds io.magentos.exec.any.
    #[arg(long)]
    exec_any: bool,
}

impl Command {
    /// Runs one kits command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Catalog => print(&client.api().kit_catalog().await?),
            Self::Packs(command) => command.run(client).await,
            Self::Settings(command) => command.run(client).await,
            Self::Layers(args) => print(&client.api().kit_layers(args.scope.scope()).await?),
            Self::Profile(args) => profile(client, args).await,
            Self::Image(command) => command.run(client).await,
        }
    }
}

fn print<T: serde::Serialize>(value: &T) -> Result<(), CliError> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

impl PacksCommand {
    async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List => print(&client.api().kit_catalog().await?.packs),
            Self::Reload => print(&client.api().reload_kit_catalog().await?),
            Self::Validate { file } => validate(&file),
            Self::Detect { path, packs } => detect(path.as_deref(), &packs),
        }
    }
}

fn read(path: &Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Context(format!("cannot read {}: {error}", path.display())))
}

fn validate(file: &Path) -> Result<(), CliError> {
    let text = read(file)?;
    let name = file.display().to_string();
    let sources = [Source {
        name: &name,
        text: &text,
        origin: Origin::Operator,
    }];
    match Catalog::built_in().extend(&sources) {
        Ok(catalog) => {
            let ids: Vec<&str> = catalog
                .packs()
                .filter(|pack| pack.origin == Origin::Operator)
                .map(|pack| pack.id.as_str())
                .collect();
            let listed = ids.join(", ");
            println!("ok: {}", if ids.is_empty() { "no pack" } else { &listed });
            Ok(())
        }
        Err(errors) => Err(CliError::Context(errors.to_string())),
    }
}

/// Top-level file names, and the extensions of files up to a few levels down.
fn facts_of(root: &Path) -> Result<RepoFacts, CliError> {
    fn walk(dir: &Path, depth: usize, root: &Path, paths: &mut Vec<String>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), ".git" | "node_modules" | "target" | ".venv") {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, root, paths)?;
                }
            } else if let Ok(relative) = path.strip_prefix(root) {
                paths.push(
                    relative
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    walk(root, 0, root, &mut paths)
        .map_err(|error| CliError::Context(format!("cannot read {}: {error}", root.display())))?;
    Ok(RepoFacts::from_paths(paths.iter().map(String::as_str)))
}

fn detect(path: Option<&Path>, packs: &[PathBuf]) -> Result<(), CliError> {
    let texts: Vec<(String, String)> = packs
        .iter()
        .map(|file| Ok((file.display().to_string(), read(file)?)))
        .collect::<Result<_, CliError>>()?;
    let sources: Vec<Source<'_>> = texts
        .iter()
        .map(|(name, text)| Source {
            name,
            text,
            origin: Origin::Operator,
        })
        .collect();
    let catalog = Catalog::built_in()
        .extend(&sources)
        .map_err(|errors| CliError::Context(errors.to_string()))?;
    let facts = facts_of(path.unwrap_or(Path::new(".")))?;
    match catalog.detect(&facts, None) {
        Some(pack) => {
            println!("{} {} ({})", pack.id, pack.version, pack.name);
            Ok(())
        }
        None => Err(CliError::Context("no pack matches this directory".into())),
    }
}

impl SettingsCommand {
    async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Get(args) => print(&client.api().kit_settings(args.scope.scope()).await?),
            Self::Set(args) => set(client, *args).await,
        }
    }
}

async fn set(client: &ApiClient, args: SetArgs) -> Result<(), CliError> {
    let scope = args.scope.scope();
    let settings = match &args.file {
        Some(file) => serde_json::from_str(&read(file)?)?,
        None => {
            let mut settings = client.api().kit_settings(scope).await?.settings;
            apply(&mut settings, &args)?;
            settings
        }
    };
    client
        .run_operation(
            Operation::SetKitSettings {
                request: Box::new(SetKitSettingsRequest { scope, settings }),
            },
            args.idempotency_key,
        )
        .await
}

fn apply(settings: &mut KitSettings, args: &SetArgs) -> Result<(), CliError> {
    if args.enable {
        settings.enabled = Some(true);
    }
    if args.disable {
        settings.enabled = Some(false);
    }
    for pack in &args.kit {
        settings.kits.insert(
            pack.clone(),
            KitPolicy {
                enabled: true,
                presets: settings
                    .kits
                    .get(pack)
                    .and_then(|policy| policy.presets.clone()),
            },
        );
    }
    for pack in &args.no_kit {
        settings.kits.insert(
            pack.clone(),
            KitPolicy {
                enabled: false,
                presets: None,
            },
        );
    }
    if let Some(mode) = &args.exec_mode {
        settings.exec_mode = Some(ExecMode::parse(mode).ok_or_else(|| {
            CliError::Context(format!(
                "exec mode is preset, allowlist, or any, not {mode:?}"
            ))
        })?);
    }
    if !args.network_host.is_empty() {
        settings.network_hosts = Some(args.network_host.iter().cloned().collect::<BTreeSet<_>>());
    }
    if let Some(memory) = args.memory_mib {
        settings.limits.memory_mib = Some(memory);
    }
    if let Some(cpu) = args.cpu_millis {
        settings.limits.cpu_millis = Some(cpu);
    }
    if let Some(timeout) = &args.timeout {
        settings.limits.timeout_seconds = Some(u64::from(
            magentos_client::parse_lifetime(timeout).map_err(CliError::Context)?,
        ));
    }
    if let Some(processes) = args.processes {
        settings.limits.processes = Some(processes);
    }
    Ok(())
}

async fn profile(client: &ApiClient, args: ProfileArgs) -> Result<(), CliError> {
    let facts = facts_of(args.path.as_deref().unwrap_or(Path::new(".")))?;
    let request = ProfileRequest {
        repository: args.repository,
        files: facts.files.into_iter().collect(),
        extensions: facts.extensions.into_iter().collect(),
        check: (!args.check.is_empty()).then_some(args.check),
        exec_any: args.exec_any,
        ..ProfileRequest::default()
    };
    print(&client.api().kit_profile(&request).await?)
}

impl ImageCommand {
    async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Request {
                pack,
                scope,
                idempotency_key,
            } => {
                let key = magentos_client::idempotency_key(idempotency_key, "cli");
                print(
                    &client
                        .api()
                        .request_kit_image(
                            &magentos_contracts::RequestImageBuild {
                                scope: scope.scope(),
                                pack,
                            },
                            &key,
                        )
                        .await?,
                )
            }
            Self::List(args) => print(&client.api().kit_images(args.scope.scope()).await?),
            Self::Show { image_id } => print(&client.api().kit_image(image_id).await?),
            #[cfg(feature = "runner")]
            Self::Build { registry } => {
                let work = std::env::temp_dir().join("magentos-builds");
                match magentos_runner::build::build_next(client.api(), registry.as_deref(), &work)
                    .await
                    .map_err(CliError::Context)?
                {
                    Some(built) => {
                        println!(
                            "{} {}: {}",
                            built.image.pack_id,
                            built.image.status.as_str(),
                            if built.verified {
                                built.image.image_ref.clone().unwrap_or_default()
                            } else {
                                built.note
                            }
                        );
                        Ok(())
                    }
                    None => {
                        println!("no build is waiting for this agent");
                        Ok(())
                    }
                }
            }
        }
    }
}
