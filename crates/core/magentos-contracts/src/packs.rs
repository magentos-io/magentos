//! Language packs: what a language is, as data.
//!
//! A pack is a TOML document that says how to detect a language in a
//! repository, which commands build and test it, which tools and versions it
//! needs, which image it starts from, and which package hosts it may reach.
//! Adding a language is adding a document: no code changes.
//!
//! A document may also define network presets (named lists of hosts) and
//! tools (a name, a version, and a checksum per platform). The catalog that
//! loads and checks them is `magentos_domain::catalog`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How a test run reports its results.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ResultFormat {
    /// The output is only text.
    #[default]
    Plain,
    /// JUnit XML at a path.
    Junit,
    /// The Test Anything Protocol on standard output.
    Tap,
    /// One JSON object per line on standard output.
    JsonLines,
}

impl ResultFormat {
    /// The name in documents.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Junit => "junit",
            Self::Tap => "tap",
            Self::JsonLines => "json-lines",
        }
    }
}

/// The pack's own facts.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackHeader {
    /// A reverse-domain identifier. Built-in packs are `io.magentos.lang.*`.
    pub id: String,
    /// `major.minor.patch`.
    pub version: String,
    /// A short name for people.
    #[serde(default)]
    pub name: String,
    /// A pack this one builds on: it starts from the parent's sections and
    /// replaces those it states.
    #[serde(default)]
    pub extends: Option<String>,
}

/// How to recognise the language in a repository.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DetectSpec {
    /// File names at the top of the repository, such as `Cargo.toml`.
    #[serde(default)]
    pub files: Vec<String>,
    /// File extensions anywhere in it, such as `.rs`.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Which pack wins when several match; the highest. Ties go to the
    /// lowest identifier.
    #[serde(default)]
    pub priority: i32,
}

/// A step that runs only when a file exists.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SetupStep {
    /// The file that makes the step run, relative to the repository.
    #[serde(default)]
    pub when_file: Option<String>,
    /// The command and its arguments. Never a shell string.
    pub argv: Vec<String>,
}

/// The commands that build, test, and check the language.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CommandsSpec {
    /// Steps before the build, such as installing dependencies.
    #[serde(default)]
    pub setup: Vec<SetupStep>,
    /// Commands that build, each an argv list.
    #[serde(default)]
    pub build: Vec<Vec<String>>,
    /// Commands that test.
    #[serde(default)]
    pub test: Vec<Vec<String>>,
    /// Commands that check style or types.
    #[serde(default)]
    pub lint: Vec<Vec<String>>,
}

impl CommandsSpec {
    /// Every command, setup first.
    pub fn all(&self) -> impl Iterator<Item = &[String]> {
        self.setup
            .iter()
            .map(|step| step.argv.as_slice())
            .chain(self.build.iter().map(Vec::as_slice))
            .chain(self.test.iter().map(Vec::as_slice))
            .chain(self.lint.iter().map(Vec::as_slice))
    }
}

/// A tool a pack or a kit asks for, by name and version.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ToolRef {
    /// The tool's name in the registry.
    pub name: String,
    /// The version, exactly.
    pub version: String,
}

/// The image a kit starts from.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ImageSpec {
    /// The base image: a name with a tag or a digest. A build resolves it to
    /// a digest and records that.
    #[serde(default)]
    pub base: String,
    /// System packages, each `name` or `name=version`, from allowlisted
    /// repositories. Only a build installs them.
    #[serde(default)]
    pub apt: Vec<String>,
    /// Tools from the registry.
    #[serde(default)]
    pub tools: Vec<ToolRef>,
    /// Environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Which package hosts the language reaches.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct NetworkSpec {
    /// Named lists of hosts, such as `rust-packages`.
    #[serde(default)]
    pub presets: Vec<String>,
}

/// How a test run reports.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ResultsSpec {
    /// The format.
    #[serde(default)]
    pub format: ResultFormat,
    /// Where the report is written, for formats that write a file.
    #[serde(default)]
    pub path: Option<String>,
}

/// A language pack as written.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackDocument {
    /// The pack's own facts.
    pub pack: PackHeader,
    /// How to detect it.
    #[serde(default)]
    pub detect: Option<DetectSpec>,
    /// Its commands.
    #[serde(default)]
    pub commands: Option<CommandsSpec>,
    /// The versions of tools it needs, by capability name: `rust = ">=1.85"`.
    #[serde(default)]
    pub requires: Option<BTreeMap<String, String>>,
    /// Its image.
    #[serde(default)]
    pub image: Option<ImageSpec>,
    /// Its package hosts.
    #[serde(default)]
    pub network: Option<NetworkSpec>,
    /// Its results.
    #[serde(default)]
    pub results: Option<ResultsSpec>,
}

/// A named list of hosts.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PresetSpec {
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// The hosts, exact names.
    pub hosts: Vec<String>,
}

/// One platform's download of a tool.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ToolDownload {
    /// `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, and so on.
    pub platform: String,
    /// Where to fetch it, over https.
    pub url: String,
    /// The SHA-256 of what is fetched, in hex.
    pub sha256: String,
    /// The path of the program inside the unpacked archive, relative to its
    /// root; the archive itself when empty.
    #[serde(default)]
    pub bin: Option<String>,
}

/// A tool kits may install, at one version.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ToolSpec {
    /// The name.
    pub name: String,
    /// The version.
    pub version: String,
    /// Where to get it, per platform.
    pub downloads: Vec<ToolDownload>,
}

/// A catalog file: any mix of a pack, presets, and tools. The pack's sections
/// sit beside its `[pack]` table, not inside it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CatalogDocument {
    /// The language pack's own facts; the sections below belong to it.
    #[serde(default)]
    pub pack: Option<PackHeader>,
    /// How to detect it.
    #[serde(default)]
    pub detect: Option<DetectSpec>,
    /// Its commands.
    #[serde(default)]
    pub commands: Option<CommandsSpec>,
    /// The versions of tools it needs, by capability name: `rust = ">=1.85"`.
    #[serde(default)]
    pub requires: Option<BTreeMap<String, String>>,
    /// Its image.
    #[serde(default)]
    pub image: Option<ImageSpec>,
    /// Its package hosts.
    #[serde(default)]
    pub network: Option<NetworkSpec>,
    /// Its results.
    #[serde(default)]
    pub results: Option<ResultsSpec>,
    /// Named host lists.
    #[serde(default)]
    pub presets: BTreeMap<String, PresetSpec>,
    /// Tools.
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
}

impl CatalogDocument {
    /// The pack the document defines, with its sections.
    pub fn pack_document(&self) -> Option<PackDocument> {
        self.pack.as_ref().map(|pack| PackDocument {
            pack: pack.clone(),
            detect: self.detect.clone(),
            commands: self.commands.clone(),
            requires: self.requires.clone(),
            image: self.image.clone(),
            network: self.network.clone(),
            results: self.results.clone(),
        })
    }
}

/// A pack as the API and the front ends list it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PackSummary {
    /// The identifier.
    pub id: String,
    /// The version.
    pub version: String,
    /// The name for people.
    pub name: String,
    /// Where it came from: `built-in`, `operator`, or `repository`.
    pub origin: String,
    /// Files and extensions that make it match.
    pub detect: DetectSpec,
    /// The commands it runs.
    pub commands: CommandsSpec,
    /// The versions it requires.
    pub requires: BTreeMap<String, String>,
    /// Its package host presets.
    pub presets: Vec<String>,
    /// Its base image.
    pub image_base: String,
    /// Its results format.
    pub results: ResultsSpec,
}
