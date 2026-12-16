//! The catalog: the language packs, network presets, and tools a deployment
//! knows, loaded from documents.
//!
//! A language is a document ([`magentos_contracts::PackDocument`]), so adding
//! one needs no code and no rebuild. The catalog checks what it loads and
//! loads all of it or none: one bad document leaves the catalog as it was.
//!
//! Where a document came from decides what it may say. The built-in ones are
//! embedded. An operator's may add and replace packs, presets, and tools. A
//! repository's may only narrow a pack the catalog already has: its commands,
//! its results, and a subset of its presets.
//!
//! The module is pure: it takes the text of documents and returns a
//! [`Catalog`]. Reading a directory is the caller's.

use std::collections::{BTreeMap, BTreeSet};

use magentos_contracts::{
    CapabilityKind, CatalogDocument, CommandsSpec, Constraint, DetectSpec, ImageSpec, NetworkSpec,
    PackDocument, PackSummary, PresetSpec, ResultsSpec, ToolSpec,
};
use thiserror::Error;

const BUILT_IN_SOURCES: [(&str, &str); 8] = [
    ("presets.toml", include_str!("packs/presets.toml")),
    ("python.pack.toml", include_str!("packs/python.pack.toml")),
    ("rust.pack.toml", include_str!("packs/rust.pack.toml")),
    ("go.pack.toml", include_str!("packs/go.pack.toml")),
    ("cpp.pack.toml", include_str!("packs/cpp.pack.toml")),
    ("cpp-make.pack.toml", include_str!("packs/cpp-make.pack.toml")),
    ("java.pack.toml", include_str!("packs/java.pack.toml")),
    ("java-gradle.pack.toml", include_str!("packs/java-gradle.pack.toml")),
];

const SHELLS: [&str; 8] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "cmd",
    "powershell",
    "pwsh",
];
const PLATFORMS: [&str; 6] = [
    "linux-x86_64",
    "linux-aarch64",
    "macos-x86_64",
    "macos-aarch64",
    "windows-x86_64",
    "windows-aarch64",
];

/// Where a document came from.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Origin {
    /// Embedded in the program.
    BuiltIn,
    /// Placed by the operator of the deployment.
    Operator,
    /// Carried by a repository: it can only narrow a pack.
    Repository,
}

impl Origin {
    /// The name the API reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built-in",
            Self::Operator => "operator",
            Self::Repository => "repository",
        }
    }
}

/// The text of one document, and where it came from.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    /// A name for error messages, such as a file name.
    pub name: &'a str,
    /// The TOML text.
    pub text: &'a str,
    /// Where it came from.
    pub origin: Origin,
}

/// One document that failed to load, and why.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("{source_name}: {message}")]
pub struct LoadError {
    /// The document.
    pub source_name: String,
    /// What is wrong with it.
    pub message: String,
}

/// Every problem found while loading. Nothing was applied.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
pub struct LoadErrors(pub Vec<LoadError>);

/// A language pack, resolved against the pack it extends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pack {
    /// The identifier.
    pub id: String,
    /// The version.
    pub version: String,
    /// The name for people.
    pub name: String,
    /// Where it came from.
    pub origin: Origin,
    /// The pack it extends.
    pub extends: Option<String>,
    /// How to detect it.
    pub detect: DetectSpec,
    /// Its commands.
    pub commands: CommandsSpec,
    /// The versions it requires.
    pub requires: BTreeMap<String, String>,
    /// Its image.
    pub image: ImageSpec,
    /// Its package hosts.
    pub network: NetworkSpec,
    /// Its results.
    pub results: ResultsSpec,
}

impl Pack {
    /// The pack as the API lists it.
    pub fn summary(&self) -> PackSummary {
        PackSummary {
            id: self.id.clone(),
            version: self.version.clone(),
            name: self.name.clone(),
            origin: self.origin.as_str().to_owned(),
            detect: self.detect.clone(),
            commands: self.commands.clone(),
            requires: self.requires.clone(),
            presets: self.network.presets.clone(),
            image_base: self.image.base.clone(),
            results: self.results.clone(),
        }
    }
}

/// What is known of a repository's files, to detect its language.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RepoFacts {
    /// Names of the files at the top of the repository.
    pub files: BTreeSet<String>,
    /// Extensions of the files anywhere in it, with their dot, lower case.
    pub extensions: BTreeSet<String>,
}

impl RepoFacts {
    /// Facts from the repository's file paths, relative and `/`-separated.
    pub fn from_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut facts = Self::default();
        for path in paths {
            let path = path.trim_start_matches("./");
            if !path.contains('/') {
                facts.files.insert(path.to_owned());
            }
            if let Some(name) = path.rsplit('/').next()
                && let Some((stem, extension)) = name.rsplit_once('.')
                && !stem.is_empty()
            {
                facts
                    .extensions
                    .insert(format!(".{}", extension.to_ascii_lowercase()));
            }
        }
        facts
    }
}

/// The packs, presets, and tools a deployment knows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Catalog {
    packs: BTreeMap<String, Pack>,
    presets: BTreeMap<String, PresetSpec>,
    tools: BTreeMap<(String, String), ToolSpec>,
}

impl Catalog {
    /// The built-in packs and presets.
    pub fn built_in() -> Self {
        let sources: Vec<Source<'_>> = BUILT_IN_SOURCES
            .iter()
            .map(|(name, text)| Source {
                name,
                text,
                origin: Origin::BuiltIn,
            })
            .collect();
        Self::default()
            .extend(&sources)
            .expect("the built-in packs are valid")
    }

    /// This catalog with `sources` added: all of them, or an error and none.
    /// A pack of an id the catalog has replaces it only at the same or a
    /// higher version.
    pub fn extend(&self, sources: &[Source<'_>]) -> Result<Self, LoadErrors> {
        let mut errors = Vec::new();
        let mut parsed = Vec::new();
        for source in sources {
            match toml::from_str::<CatalogDocument>(source.text) {
                Ok(document) => parsed.push((source, document)),
                Err(error) => errors.push(LoadError {
                    source_name: source.name.to_owned(),
                    message: error.message().to_owned(),
                }),
            }
        }
        let mut next = self.clone();
        for (source, document) in &parsed {
            next.add_shared(source, document, &mut errors);
        }
        let mut waiting: Vec<(&Source<'_>, &PackDocument)> = parsed
            .iter()
            .filter_map(|(source, document)| document.pack.as_ref().map(|pack| (*source, pack)))
            .collect();
        while !waiting.is_empty() {
            let before = waiting.len();
            let mut deferred = Vec::new();
            for (source, document) in waiting {
                let ready = document
                    .pack
                    .extends
                    .as_ref()
                    .is_none_or(|parent| next.packs.contains_key(parent));
                if ready {
                    next.add_pack(source, document, &mut errors);
                } else {
                    deferred.push((source, document));
                }
            }
            waiting = deferred;
            if waiting.len() == before {
                for (source, document) in waiting {
                    errors.push(LoadError {
                        source_name: source.name.to_owned(),
                        message: format!(
                            "{} extends {}, which the catalog does not have",
                            document.pack.id,
                            document.pack.extends.as_deref().unwrap_or_default()
                        ),
                    });
                }
                break;
            }
        }
        next.check_presets(&mut errors);
        if errors.is_empty() {
            Ok(next)
        } else {
            Err(LoadErrors(errors))
        }
    }

    fn add_shared(
        &mut self,
        source: &Source<'_>,
        document: &CatalogDocument,
        errors: &mut Vec<LoadError>,
    ) {
        let mut fail = |message: String| {
            errors.push(LoadError {
                source_name: source.name.to_owned(),
                message,
            });
        };
        if source.origin == Origin::Repository
            && (!document.presets.is_empty() || !document.tools.is_empty())
        {
            fail("a repository defines neither presets nor tools".into());
            return;
        }
        for (name, preset) in &document.presets {
            match validate_preset(name, preset) {
                Ok(()) => {
                    self.presets.insert(name.clone(), preset.clone());
                }
                Err(message) => fail(message),
            }
        }
        for tool in &document.tools {
            match validate_tool(tool) {
                Ok(()) => {
                    self.tools
                        .insert((tool.name.clone(), tool.version.clone()), tool.clone());
                }
                Err(message) => fail(message),
            }
        }
    }

    fn add_pack(
        &mut self,
        source: &Source<'_>,
        document: &PackDocument,
        errors: &mut Vec<LoadError>,
    ) {
        let parent = document
            .pack
            .extends
            .as_ref()
            .and_then(|parent| self.packs.get(parent));
        match resolve_pack(source.origin, document, parent, self.packs.get(&document.pack.id)) {
            Ok(pack) => {
                self.packs.insert(pack.id.clone(), pack);
            }
            Err(message) => errors.push(LoadError {
                source_name: source.name.to_owned(),
                message,
            }),
        }
    }

    fn check_presets(&self, errors: &mut Vec<LoadError>) {
        for pack in self.packs.values() {
            for preset in &pack.network.presets {
                if !self.presets.contains_key(preset) {
                    errors.push(LoadError {
                        source_name: pack.id.clone(),
                        message: format!("it names the preset {preset}, which does not exist"),
                    });
                }
            }
        }
    }

    /// A pack by identifier.
    pub fn pack(&self, id: &str) -> Option<&Pack> {
        self.packs.get(id)
    }

    /// Every pack, by identifier.
    pub fn packs(&self) -> impl Iterator<Item = &Pack> {
        self.packs.values()
    }

    /// A preset by name.
    pub fn preset(&self, name: &str) -> Option<&PresetSpec> {
        self.presets.get(name)
    }

    /// Every preset, by name.
    pub fn presets(&self) -> &BTreeMap<String, PresetSpec> {
        &self.presets
    }

    /// A tool by name and version.
    pub fn tool(&self, name: &str, version: &str) -> Option<&ToolSpec> {
        self.tools.get(&(name.to_owned(), version.to_owned()))
    }

    /// Every tool.
    pub fn tools(&self) -> impl Iterator<Item = &ToolSpec> {
        self.tools.values()
    }

    /// The hosts of `presets`, together.
    pub fn hosts_of<'a>(&self, presets: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
        presets
            .into_iter()
            .filter_map(|name| self.presets.get(name))
            .flat_map(|preset| preset.hosts.iter().cloned())
            .collect()
    }

    /// The pack that matches `facts`: the highest priority, then the lowest
    /// identifier. Only packs in `allowed` are considered when it is given.
    /// A pack without detection rules never matches.
    pub fn detect(&self, facts: &RepoFacts, allowed: Option<&BTreeSet<String>>) -> Option<&Pack> {
        self.packs
            .values()
            .filter(|pack| allowed.is_none_or(|allowed| allowed.contains(&pack.id)))
            .filter(|pack| {
                pack.detect.files.iter().any(|file| facts.files.contains(file))
                    || pack
                        .detect
                        .extensions
                        .iter()
                        .any(|extension| facts.extensions.contains(extension))
            })
            .min_by(|a, b| {
                b.detect
                    .priority
                    .cmp(&a.detect.priority)
                    .then_with(|| a.id.cmp(&b.id))
            })
    }
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((major, minor, patch))
}

fn valid_id(id: &str) -> bool {
    let segments: Vec<&str> = id.split('.').collect();
    segments.len() >= 3
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
}

fn validate_preset(name: &str, preset: &PresetSpec) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!(
            "preset name {name:?} is lower case letters, digits, - and _"
        ));
    }
    if preset.hosts.is_empty() {
        return Err(format!("preset {name} lists no host"));
    }
    if let Some(host) = preset.hosts.iter().find(|host| !valid_host(host)) {
        return Err(format!(
            "preset {name}: {host:?} is not an exact host name (no scheme, path, port, or wildcard)"
        ));
    }
    Ok(())
}

fn validate_tool(tool: &ToolSpec) -> Result<(), String> {
    if !valid_name(&tool.name) {
        return Err(format!("tool name {:?} is not valid", tool.name));
    }
    if tool.version.trim().is_empty() || tool.version.contains(char::is_whitespace) {
        return Err(format!("tool {} has no valid version", tool.name));
    }
    if tool.downloads.is_empty() {
        return Err(format!("tool {} {} has no download", tool.name, tool.version));
    }
    for download in &tool.downloads {
        if !PLATFORMS.contains(&download.platform.as_str()) {
            return Err(format!(
                "tool {}: platform {:?} is not one of {}",
                tool.name,
                download.platform,
                PLATFORMS.join(", ")
            ));
        }
        if !download.url.starts_with("https://") {
            return Err(format!("tool {}: a download is over https", tool.name));
        }
        if download.sha256.len() != 64
            || !download.sha256.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(format!(
                "tool {} {} has no SHA-256 checksum for {}: every download needs one",
                tool.name, tool.version, download.platform
            ));
        }
        if let Some(bin) = &download.bin
            && (bin.starts_with('/') || bin.split('/').any(|part| part == ".."))
        {
            return Err(format!("tool {}: bin stays inside the archive", tool.name));
        }
    }
    Ok(())
}

fn validate_argv(argv: &[String]) -> Result<(), String> {
    let Some(program) = argv.first() else {
        return Err("a command is not empty".into());
    };
    if argv
        .iter()
        .any(|word| word.is_empty() || word.contains(['\0', '\n', '\r']))
    {
        return Err(format!(
            "command {argv:?} has an empty word or a control character"
        ));
    }
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if SHELLS.contains(&name)
        && argv
            .iter()
            .skip(1)
            .any(|word| matches!(word.as_str(), "-c" | "/c" | "-Command" | "-command"))
    {
        return Err(format!(
            "command {argv:?} runs a shell string; give the program and its arguments"
        ));
    }
    if program.split(['/', '\\']).any(|part| part == "..") {
        return Err(format!("command {argv:?} leaves the repository"));
    }
    Ok(())
}

fn validate_commands(commands: &CommandsSpec) -> Result<(), String> {
    for argv in commands.all() {
        validate_argv(argv)?;
    }
    for step in &commands.setup {
        if let Some(file) = &step.when_file
            && (file.starts_with('/') || file.split('/').any(|part| part == ".."))
        {
            return Err(format!("when_file {file:?} stays inside the repository"));
        }
    }
    Ok(())
}

fn validate_image(image: &ImageSpec) -> Result<(), String> {
    if image.base.contains(char::is_whitespace) || image.base.contains('\0') {
        return Err("the base image is a name with no spaces".into());
    }
    for package in &image.apt {
        let (name, version) = package
            .split_once('=')
            .map_or((package.as_str(), None), |(name, version)| {
                (name, Some(version))
            });
        let name_ok = !name.is_empty()
            && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
        let version_ok = version.is_none_or(|version| {
            !version.is_empty() && !version.contains(char::is_whitespace)
        });
        if !name_ok || !version_ok {
            return Err(format!("apt package {package:?} is not name or name=version"));
        }
    }
    for tool in &image.tools {
        if !valid_name(&tool.name) || tool.version.trim().is_empty() {
            return Err(format!("tool {:?} needs a name and a version", tool.name));
        }
    }
    for (key, value) in &image.env {
        let key_ok = !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && !key.chars().next().is_some_and(|c| c.is_ascii_digit());
        if !key_ok || key.starts_with("MAGENTOS_") || value.contains('\0') {
            return Err(format!(
                "environment variable {key:?} is not allowed: names are upper case, and \
                 MAGENTOS_* belong to the runner"
            ));
        }
    }
    Ok(())
}

fn validate_detect(detect: &DetectSpec) -> Result<(), String> {
    if let Some(file) = detect
        .files
        .iter()
        .find(|file| file.is_empty() || file.contains('/'))
    {
        return Err(format!("detect file {file:?} is a name at the top of the repository"));
    }
    if let Some(extension) = detect
        .extensions
        .iter()
        .find(|extension| extension.len() < 2 || !extension.starts_with('.'))
    {
        return Err(format!("detect extension {extension:?} starts with a dot"));
    }
    Ok(())
}

fn resolve_pack(
    origin: Origin,
    document: &PackDocument,
    parent: Option<&Pack>,
    existing: Option<&Pack>,
) -> Result<Pack, String> {
    let header = &document.pack;
    if !valid_id(&header.id) {
        return Err(format!(
            "pack id {:?} is a reverse-domain name of at least three lower case segments",
            header.id
        ));
    }
    let version = parse_version(&header.version).ok_or_else(|| {
        format!("pack {} version {:?} is major.minor.patch", header.id, header.version)
    })?;
    if origin == Origin::Repository {
        if header.id.starts_with("io.magentos.") {
            return Err("a repository's pack may not use an io.magentos id".into());
        }
        let Some(parent) = parent else {
            return Err(format!("a repository's pack {} extends a pack", header.id));
        };
        if document.detect.is_some() || document.requires.is_some() || document.image.is_some() {
            return Err(format!(
                "a repository's pack {} may only narrow commands, results, and presets",
                header.id
            ));
        }
        if let Some(network) = &document.network
            && let Some(extra) = network
                .presets
                .iter()
                .find(|preset| !parent.network.presets.contains(preset))
        {
            return Err(format!(
                "pack {} names the preset {extra}, which its parent {} does not allow",
                header.id, parent.id
            ));
        }
    }
    if let Some(existing) = existing {
        let found = parse_version(&existing.version).unwrap_or((0, 0, 0));
        if origin == Origin::Repository || existing.origin == Origin::Repository {
            return Err(format!("pack {} is already defined", header.id));
        }
        if version < found {
            return Err(format!(
                "pack {} {} is older than the loaded {}",
                header.id, header.version, existing.version
            ));
        }
    }
    if let Some(commands) = &document.commands {
        validate_commands(commands)?;
    }
    if let Some(image) = &document.image {
        validate_image(image)?;
    }
    if let Some(detect) = &document.detect {
        validate_detect(detect)?;
    }
    if let Some(results) = &document.results
        && let Some(path) = &results.path
        && (path.starts_with('/') || path.split('/').any(|part| part == ".."))
    {
        return Err(format!("results path {path:?} stays inside the repository"));
    }
    let requires = document
        .requires
        .clone()
        .or_else(|| parent.map(|parent| parent.requires.clone()))
        .unwrap_or_default();
    for (name, value) in &requires {
        if !valid_name(name) {
            return Err(format!("requirement name {name:?} is not valid"));
        }
        Constraint::parse(CapabilityKind::Software, value)
            .map_err(|error| format!("requirement {name} = {value:?}: {error}"))?;
    }
    let detect = if origin == Origin::Repository {
        DetectSpec::default()
    } else {
        document
            .detect
            .clone()
            .or_else(|| parent.map(|parent| parent.detect.clone()))
            .unwrap_or_default()
    };
    let pack = Pack {
        id: header.id.clone(),
        version: header.version.clone(),
        name: if header.name.is_empty() {
            header.id.clone()
        } else {
            header.name.clone()
        },
        origin,
        extends: header.extends.clone(),
        detect,
        commands: document
            .commands
            .clone()
            .or_else(|| parent.map(|parent| parent.commands.clone()))
            .unwrap_or_default(),
        requires,
        image: document
            .image
            .clone()
            .or_else(|| parent.map(|parent| parent.image.clone()))
            .unwrap_or_default(),
        network: document
            .network
            .clone()
            .or_else(|| parent.map(|parent| parent.network.clone()))
            .unwrap_or_default(),
        results: document
            .results
            .clone()
            .or_else(|| parent.map(|parent| parent.results.clone()))
            .unwrap_or_default(),
    };
    if pack.commands.all().next().is_none() {
        return Err(format!("pack {} has no commands", pack.id));
    }
    Ok(pack)
}
