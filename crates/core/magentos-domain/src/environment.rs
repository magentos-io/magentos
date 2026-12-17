//! Which values a task receives from the layers of its environments
//! (ADR 0013).
//!
//! Layers, last wins: owner base, project base, repository base, owner
//! environment, project environment, repository environment. The environment
//! beats the base, and the narrower scope beats the wider one.

use std::collections::BTreeMap;

/// How narrow the scope that defines an entry is.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Level {
    /// The organisation, or the user who owns the project.
    Owner,
    /// The project.
    Project,
    /// The repository.
    Repository,
}

/// One variable or secret as a scope defines it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry<V> {
    /// The scope's level.
    pub level: Level,
    /// The environment it belongs to, or `None` for the scope's base layer.
    pub environment: Option<String>,
    /// The environment variable it becomes.
    pub name: String,
    /// What the entry carries: a value, a reference, an exposure.
    pub value: V,
}

/// The entry that won for a name, and the ones it hid.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resolved<V> {
    /// The winner.
    pub entry: Entry<V>,
    /// Entries of the same name that it overrides, narrowest first.
    pub overridden: Vec<Entry<V>>,
}

/// The position of an entry in the order above: higher wins.
fn rank<V>(entry: &Entry<V>, selected: Option<&str>) -> Option<u8> {
    let level = entry.level as u8;
    match (&entry.environment, selected) {
        (None, _) => Some(level),
        (Some(name), Some(selected)) if name == selected => Some(3 + level),
        // An environment that was not selected contributes nothing.
        (Some(_), _) => None,
    }
}

/// Resolves entries for the selected environment, one winner per name,
/// ordered by name.
pub fn resolve<V: Clone>(entries: &[Entry<V>], selected: Option<&str>) -> Vec<Resolved<V>> {
    let mut by_name: BTreeMap<&str, Vec<(u8, &Entry<V>)>> = BTreeMap::new();
    for entry in entries {
        if let Some(rank) = rank(entry, selected) {
            by_name.entry(&entry.name).or_default().push((rank, entry));
        }
    }
    by_name
        .into_values()
        .map(|mut layers| {
            layers.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
            let mut layers = layers.into_iter().map(|(_, entry)| entry.clone());
            Resolved {
                entry: layers.next().expect("a name has at least one entry"),
                overridden: layers.collect(),
            }
        })
        .collect()
}

/// The environment a task runs with: its own, else its repository's, else
/// only the base layers.
pub fn agent_environment<'a>(
    task: Option<&'a str>,
    repository: Option<&'a str>,
) -> Option<&'a str> {
    task.or(repository)
}

/// What agents may do with an environment's variables.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VariableAccess {
    /// Agents neither receive nor propose variables.
    #[default]
    None,
    /// Agents receive them.
    Read,
    /// Agents receive them and may propose changes.
    ReadWrite,
}

/// What agents may do with an environment's secrets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SecretAccess {
    /// Agents neither receive nor propose secrets.
    #[default]
    None,
    /// Agents receive them.
    Read,
    /// Agents may propose a value but never receive one.
    Write,
    /// Both.
    ReadWrite,
}

impl VariableAccess {
    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "read" => Some(Self::Read),
            "read_write" => Some(Self::ReadWrite),
            _ => None,
        }
    }

    /// Whether the parcel carries the variables.
    pub fn delivers(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Whether an agent may propose a change.
    pub fn may_propose(self) -> bool {
        matches!(self, Self::ReadWrite)
    }
}

impl SecretAccess {
    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "read_write" => Some(Self::ReadWrite),
            _ => None,
        }
    }

    /// Whether the parcel carries the secrets.
    pub fn delivers(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    /// Whether an agent may propose a change.
    pub fn may_propose(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(level: Level, environment: Option<&str>, name: &str, value: &str) -> Entry<String> {
        Entry {
            level,
            environment: environment.map(str::to_owned),
            name: name.to_owned(),
            value: value.to_owned(),
        }
    }

    fn winner(entries: &[Entry<String>], selected: Option<&str>, name: &str) -> Option<String> {
        resolve(entries, selected)
            .into_iter()
            .find(|resolved| resolved.entry.name == name)
            .map(|resolved| resolved.entry.value)
    }

    #[test]
    fn every_layer_beats_the_one_before() {
        // Listed from the lowest layer up; each one must beat all before it.
        let layers = [
            (Level::Owner, None),
            (Level::Project, None),
            (Level::Repository, None),
            (Level::Owner, Some("test")),
            (Level::Project, Some("test")),
            (Level::Repository, Some("test")),
        ];
        for top in 1..=layers.len() {
            let entries: Vec<_> = layers[..top]
                .iter()
                .enumerate()
                .map(|(index, (level, environment))| {
                    entry(*level, *environment, "A", &index.to_string())
                })
                .collect();
            assert_eq!(
                winner(&entries, Some("test"), "A"),
                Some((top - 1).to_string()),
                "with {top} layers"
            );
        }
    }

    #[test]
    fn an_owner_environment_beats_a_repository_base() {
        let entries = [
            entry(Level::Repository, None, "A", "repo-base"),
            entry(Level::Owner, Some("test"), "A", "owner-env"),
        ];
        assert_eq!(
            winner(&entries, Some("test"), "A").as_deref(),
            Some("owner-env")
        );
    }

    #[test]
    fn other_environments_contribute_nothing() {
        let entries = [
            entry(Level::Project, Some("staging"), "A", "staging"),
            entry(Level::Owner, None, "B", "base"),
        ];
        assert_eq!(winner(&entries, Some("test"), "A"), None);
        assert_eq!(winner(&entries, None, "A"), None);
        assert_eq!(winner(&entries, None, "B").as_deref(), Some("base"));
    }

    #[test]
    fn the_winner_lists_what_it_hid_narrowest_first() {
        let entries = [
            entry(Level::Owner, None, "A", "1"),
            entry(Level::Repository, None, "A", "3"),
            entry(Level::Project, None, "A", "2"),
        ];
        let resolved = resolve(&entries, None);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].entry.value, "3");
        let hidden: Vec<_> = resolved[0]
            .overridden
            .iter()
            .map(|e| e.value.as_str())
            .collect();
        assert_eq!(hidden, ["2", "1"]);
    }

    #[test]
    fn names_come_out_in_order() {
        let entries = [
            entry(Level::Owner, None, "B", "1"),
            entry(Level::Owner, None, "A", "1"),
        ];
        let names: Vec<_> = resolve(&entries, None)
            .into_iter()
            .map(|resolved| resolved.entry.name)
            .collect();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn the_task_chooses_before_the_repository() {
        assert_eq!(agent_environment(Some("a"), Some("b")), Some("a"));
        assert_eq!(agent_environment(None, Some("b")), Some("b"));
        assert_eq!(agent_environment(None, None), None);
    }

    #[test]
    fn stored_access_names_parse() {
        assert_eq!(SecretAccess::parse("write"), Some(SecretAccess::Write));
        assert_eq!(
            SecretAccess::parse("read_write"),
            Some(SecretAccess::ReadWrite)
        );
        assert_eq!(SecretAccess::parse("rw"), None);
        assert_eq!(VariableAccess::parse("read"), Some(VariableAccess::Read));
        assert_eq!(VariableAccess::parse("write"), None);
    }

    #[test]
    fn write_only_secrets_are_proposed_never_delivered() {
        assert!(!SecretAccess::Write.delivers());
        assert!(SecretAccess::Write.may_propose());
        assert!(SecretAccess::Read.delivers() && !SecretAccess::Read.may_propose());
        assert!(!SecretAccess::None.delivers() && !SecretAccess::None.may_propose());
        assert!(VariableAccess::Read.delivers() && !VariableAccess::Read.may_propose());
        assert!(VariableAccess::ReadWrite.may_propose());
        assert!(!VariableAccess::None.delivers());
    }
}
