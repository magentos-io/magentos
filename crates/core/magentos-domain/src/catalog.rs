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
    (
        "cpp-make.pack.toml",
        include_str!("packs/cpp-make.pack.toml"),
    ),
    ("java.pack.toml", include_str!("packs/java.pack.toml")),
    (
        "java-gradle.pack.toml",
        include_str!("packs/java-gradle.pack.toml"),
    ),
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
        let packs: Vec<(&Source<'_>, PackDocument)> = parsed
            .iter()
            .filter_map(|(source, document)| document.pack_document().map(|pack| (*source, pack)))
            .collect();
        let mut waiting: Vec<(&Source<'_>, &PackDocument)> =
            packs.iter().map(|(source, pack)| (*source, pack)).collect();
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
        match resolve_pack(
            source.origin,
            document,
            parent,
            self.packs.get(&document.pack.id),
        ) {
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
        self.detect_all(facts, allowed).into_iter().next()
    }

    /// Every pack that matches `facts`, the highest priority first, then by
    /// identifier: a repository in several languages matches several. Packs
    /// that are variants of one language, because one extends the other or
    /// they detect the same extension (C++ with CMake or Make), count once,
    /// as the highest priority of them.
    pub fn detect_all(&self, facts: &RepoFacts, allowed: Option<&BTreeSet<String>>) -> Vec<&Pack> {
        let mut matched: Vec<&Pack> = self
            .packs
            .values()
            .filter(|pack| allowed.is_none_or(|allowed| allowed.contains(&pack.id)))
            .filter(|pack| {
                pack.detect
                    .files
                    .iter()
                    .any(|file| facts.files.contains(file))
                    || pack
                        .detect
                        .extensions
                        .iter()
                        .any(|extension| facts.extensions.contains(extension))
            })
            .collect();
        matched.sort_by(|a, b| {
            b.detect
                .priority
                .cmp(&a.detect.priority)
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut kept: Vec<&Pack> = Vec::new();
        for pack in matched {
            let variant = kept.iter().any(|other| {
                pack.extends.as_deref() == Some(other.id.as_str())
                    || other.extends.as_deref() == Some(pack.id.as_str())
                    || pack
                        .detect
                        .extensions
                        .iter()
                        .any(|extension| other.detect.extensions.contains(extension))
            });
            if !variant {
                kept.push(pack);
            }
        }
        kept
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
        return Err(format!(
            "tool {} {} has no download",
            tool.name, tool.version
        ));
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
        if download.sha256.len() != 64 || !download.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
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
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
        let version_ok = version
            .is_none_or(|version| !version.is_empty() && !version.contains(char::is_whitespace));
        if !name_ok || !version_ok {
            return Err(format!(
                "apt package {package:?} is not name or name=version"
            ));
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
        return Err(format!(
            "detect file {file:?} is a name at the top of the repository"
        ));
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
        format!(
            "pack {} version {:?} is major.minor.patch",
            header.id, header.version
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    const ELIXIR: &str = include_str!("../../../../docs/packs/elixir.pack.toml");

    fn operator<'a>(name: &'a str, text: &'a str) -> Source<'a> {
        Source {
            name,
            text,
            origin: Origin::Operator,
        }
    }

    fn facts(files: &[&str], extensions: &[&str]) -> RepoFacts {
        RepoFacts {
            files: files.iter().map(|name| (*name).to_owned()).collect(),
            extensions: extensions.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn the_built_in_catalog_knows_the_five_languages() {
        let catalog = Catalog::built_in();
        let ids: Vec<&str> = catalog.packs().map(|pack| pack.id.as_str()).collect();

        for expected in [
            "io.magentos.lang.python",
            "io.magentos.lang.rust",
            "io.magentos.lang.go",
            "io.magentos.lang.cpp",
            "io.magentos.lang.java",
        ] {
            assert!(ids.contains(&expected), "{expected} in {ids:?}");
        }
        assert!(catalog.preset("python-packages").is_some());
        assert!(
            catalog
                .hosts_of(&["rust-packages".to_owned()])
                .contains("crates.io")
        );
    }

    #[test]
    fn a_directory_is_detected_by_its_manifest_and_the_highest_priority_wins() {
        let catalog = Catalog::built_in();
        let detect = |facts: &RepoFacts| catalog.detect(facts, None).map(|pack| pack.id.clone());

        assert_eq!(
            detect(&facts(&["Cargo.toml"], &[".rs"])).as_deref(),
            Some("io.magentos.lang.rust")
        );
        assert_eq!(
            detect(&facts(&["pyproject.toml"], &[])).as_deref(),
            Some("io.magentos.lang.python")
        );
        assert_eq!(
            detect(&facts(&["go.mod"], &[])).as_deref(),
            Some("io.magentos.lang.go")
        );
        assert_eq!(
            detect(&facts(&["pom.xml"], &[])).as_deref(),
            Some("io.magentos.lang.java")
        );
        assert_eq!(
            detect(&facts(&["build.gradle.kts"], &[])).as_deref(),
            Some("io.magentos.lang.java-gradle")
        );
        assert_eq!(
            detect(&facts(&["CMakeLists.txt", "Makefile"], &[])).as_deref(),
            Some("io.magentos.lang.cpp"),
            "CMake outranks Make"
        );
        assert_eq!(
            detect(&facts(&["Makefile"], &[])).as_deref(),
            Some("io.magentos.lang.cpp-make")
        );
        assert_eq!(detect(&facts(&["README.md"], &[".md"])), None);
    }

    #[test]
    fn a_repository_in_several_languages_matches_each_but_variants_count_once() {
        let catalog = Catalog::built_in();
        let ids = |facts: &RepoFacts| -> Vec<String> {
            catalog
                .detect_all(facts, None)
                .iter()
                .map(|pack| pack.id.clone())
                .collect()
        };

        let both = ids(&facts(&["Cargo.toml", "Makefile"], &[".rs", ".py", ".c"]));

        assert!(both.contains(&"io.magentos.lang.rust".to_owned()));
        assert!(both.contains(&"io.magentos.lang.python".to_owned()));
        let cpp = both.iter().filter(|id| id.contains(".cpp")).count();
        assert_eq!(cpp, 1, "cpp and cpp-make are variants of one language");
        assert_eq!(
            catalog
                .detect(&facts(&["Cargo.toml"], &[".rs"]), None)
                .map(|pack| pack.id.as_str()),
            Some("io.magentos.lang.rust")
        );
    }

    #[test]
    fn facts_come_from_paths() {
        let facts =
            RepoFacts::from_paths(["Cargo.toml", "src/main.RS", "docs/a/b.md", ".gitignore"]);

        assert!(facts.files.contains("Cargo.toml"));
        assert!(!facts.files.contains("src/main.RS"));
        assert!(facts.extensions.contains(".rs"));
        assert!(facts.extensions.contains(".md"));
        assert!(
            !facts.extensions.contains(".gitignore"),
            "a dotfile has no extension"
        );
    }

    #[test]
    fn a_sixth_language_loads_from_a_document_without_a_rebuild() {
        let catalog = Catalog::built_in()
            .extend(&[operator("elixir.pack.toml", ELIXIR)])
            .unwrap();

        let found = catalog
            .detect(&facts(&["mix.exs"], &[".ex"]), None)
            .unwrap();
        assert_eq!(found.id, "io.magentos.lang.elixir");
        assert_eq!(found.origin, Origin::Operator);
        assert_eq!(found.commands.test, [["mix".to_owned(), "test".to_owned()]]);
        assert!(catalog.hosts_of(&found.network.presets).contains("hex.pm"));
    }

    #[test]
    fn a_bad_document_changes_nothing() {
        let before = Catalog::built_in();
        let broken =
            "[pack]\nid = \"not valid\"\nversion = \"1.0.0\"\n[commands]\nbuild = [[\"make\"]]\n";

        let error = before
            .extend(&[operator("good.toml", ELIXIR), operator("bad.toml", broken)])
            .unwrap_err();

        assert!(error.to_string().contains("bad.toml"), "{error}");
        assert!(
            before.pack("io.magentos.lang.elixir").is_none(),
            "the good one was not applied either"
        );
    }

    fn rejects(text: &str, mentions: &str) {
        let error = Catalog::built_in()
            .extend(&[operator("doc.toml", text)])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(mentions),
            "{error:?} should mention {mentions:?}"
        );
    }

    fn pack(extra: &str) -> String {
        format!(
            "[pack]\nid = \"com.example.lang.zig\"\nversion = \"1.0.0\"\n[detect]\nfiles = [\"build.zig\"]\n[commands]\n{extra}\n"
        )
    }

    #[test]
    fn a_command_that_runs_a_shell_string_or_leaves_the_repository_is_refused() {
        rejects(
            &pack("build = [[\"sh\", \"-c\", \"zig build\"]]"),
            "shell string",
        );
        rejects(
            &pack("build = [[\"bash\", \"-c\", \"zig build\"]]"),
            "shell string",
        );
        rejects(
            &pack("build = [[\"cmd.exe\", \"/c\", \"zig build\"]]"),
            "shell string",
        );
        rejects(&pack("build = [[\"../zig\"]]"), "leaves the repository");
        rejects(&pack("build = [[\"zig\", \"\"]]"), "empty word");
        rejects(&pack("build = [[]]"), "not empty");
        assert!(
            Catalog::built_in()
                .extend(&[operator("ok.toml", &pack("build = [[\"zig\", \"build\"]]"))])
                .is_ok()
        );
    }

    #[test]
    fn requirements_ids_versions_presets_and_environments_are_checked() {
        let with = |extra: &str| format!("{}\n{extra}", pack("build = [[\"zig\", \"build\"]]"));
        rejects(&with("[requires]\nzig = \">=banana\""), "requirement zig");
        rejects(&with("[network]\npresets = [\"nowhere\"]"), "nowhere");
        rejects(
            &with("[image]\nenv = { MAGENTOS_TOKEN = \"x\" }"),
            "MAGENTOS_",
        );
        rejects(&with("[image]\napt = [\"bad name\"]"), "apt package");
        rejects(&with("[results]\npath = \"/etc/passwd\""), "stays inside");
        rejects(
            &pack("build = [[\"zig\"]]").replace("1.0.0", "1.0"),
            "major.minor.patch",
        );
        rejects(
            &pack("build = [[\"zig\"]]").replace("com.example.lang.zig", "zig"),
            "reverse-domain",
        );
        rejects("[unknown]\nx = 1\n", "unknown field");
    }

    #[test]
    fn a_tool_needs_https_a_platform_and_a_checksum() {
        let tool = |url: &str, sum: &str, platform: &str| {
            format!(
                "[[tools]]\nname = \"zig\"\nversion = \"0.13.0\"\n[[tools.downloads]]\nplatform = \"{platform}\"\nurl = \"{url}\"\nsha256 = \"{sum}\"\n"
            )
        };
        let sum = "a".repeat(64);
        assert!(
            Catalog::built_in()
                .extend(&[operator(
                    "t.toml",
                    &tool("https://example.com/zig", &sum, "linux-x86_64")
                )])
                .is_ok()
        );
        rejects(
            &tool("http://example.com/zig", &sum, "linux-x86_64"),
            "https",
        );
        rejects(
            &tool("https://example.com/zig", "abc", "linux-x86_64"),
            "checksum",
        );
        rejects(
            &tool("https://example.com/zig", &sum, "plan9-mips"),
            "platform",
        );
    }

    #[test]
    fn a_pack_is_replaced_only_by_the_same_or_a_newer_version() {
        let newer = ELIXIR.replace("version = \"1.0.0\"", "version = \"1.2.0\"");
        let older = ELIXIR.replace("version = \"1.0.0\"", "version = \"0.9.0\"");
        let base = Catalog::built_in()
            .extend(&[operator("a.toml", &newer)])
            .unwrap();

        assert!(base.extend(&[operator("b.toml", ELIXIR)]).is_err());
        assert!(base.extend(&[operator("c.toml", &older)]).is_err());
        assert!(base.extend(&[operator("d.toml", &newer)]).is_ok());
    }

    #[test]
    fn a_repository_can_only_narrow_a_pack_it_extends() {
        fn repository(text: &str) -> Source<'_> {
            Source {
                name: "repo.toml",
                text,
                origin: Origin::Repository,
            }
        }
        let narrower = "[pack]\nid = \"com.acme.rust-lite\"\nversion = \"1.0.0\"\nextends = \"io.magentos.lang.rust\"\n[commands]\nbuild = [[\"cargo\", \"check\"]]\n";
        let catalog = Catalog::built_in().extend(&[repository(narrower)]).unwrap();
        let pack = catalog.pack("com.acme.rust-lite").unwrap();
        assert_eq!(
            pack.commands.build,
            [["cargo".to_owned(), "check".to_owned()]]
        );
        assert_eq!(
            pack.requires,
            catalog.pack("io.magentos.lang.rust").unwrap().requires
        );
        assert_eq!(
            pack.detect,
            DetectSpec::default(),
            "a repository's pack is not detected by itself"
        );

        let broader = narrower.replace("[commands]", "[image]\nbase = \"evil:latest\"\n[commands]");
        assert!(Catalog::built_in().extend(&[repository(&broader)]).is_err());
        let wrong_hosts = narrower.replace(
            "[commands]",
            "[network]\npresets = [\"python-packages\"]\n[commands]",
        );
        assert!(
            Catalog::built_in()
                .extend(&[repository(&wrong_hosts)])
                .is_err()
        );
        let io_id = narrower.replace("com.acme.rust-lite", "io.magentos.lang.mine");
        assert!(Catalog::built_in().extend(&[repository(&io_id)]).is_err());
        let orphan = narrower.replace("extends = \"io.magentos.lang.rust\"\n", "");
        assert!(Catalog::built_in().extend(&[repository(&orphan)]).is_err());
        let presets = "[presets.mine]\nhosts = [\"example.com\"]\n";
        assert!(Catalog::built_in().extend(&[repository(presets)]).is_err());
    }
}
