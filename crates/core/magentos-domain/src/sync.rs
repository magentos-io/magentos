//! What a sync link would change (ADR 0017).
//!
//! A link has one source. On a **push** Magentos is the source and the target
//! is brought to match; on a **pull** the target is the source and Magentos is
//! brought to match. A target never discloses a secret's value, so:
//!
//! - a push cannot tell whether a secret changed and writes every one it holds;
//! - a pull cannot bring a secret in, and only reports the names the target
//!   holds that Magentos does not, for a person to set.
//!
//! Nothing is deleted from the destination unless the link asks to **prune**,
//! and a pull never deletes a Magentos secret.
//! The plan is data: the caller shows it, then applies it.

use std::collections::BTreeMap;

/// Which side is the source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Magentos is the source; the target is changed.
    Push,
    /// The target is the source; Magentos is changed.
    Pull,
}

/// What to do with one name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// The destination lacks it: create it with `value`.
    Create(String),
    /// The destination holds another value: change it to `value`.
    Update(String),
    /// The source lacks it and the link prunes: delete it.
    Delete,
    /// Push only, secrets: write the secret, which may or may not change it.
    Put,
    /// Pull only, secrets: the target holds a secret Magentos does not; a
    /// person must set it, because its value cannot be read.
    Missing,
}

/// One name and what to do with it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Step {
    /// The variable or secret.
    pub name: String,
    /// What to do.
    pub action: Action,
}

/// What a sync would change, by name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Plan {
    /// Steps on variables.
    pub variables: Vec<Step>,
    /// Steps on secrets.
    pub secrets: Vec<Step>,
}

impl Plan {
    /// Whether nothing would change.
    pub fn is_empty(&self) -> bool {
        self.variables.is_empty() && self.secrets.is_empty()
    }
}

/// Works out the steps that bring the destination of `direction` to match its
/// source. `local_*` is what Magentos holds for the link's scope and
/// environment, `remote_*` what the target holds.
pub fn plan(
    direction: Direction,
    prune: bool,
    local_variables: &[(String, String)],
    local_secrets: &[String],
    remote_variables: &[(String, String)],
    remote_secrets: &[String],
) -> Plan {
    let local: BTreeMap<&str, &str> = local_variables
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let remote: BTreeMap<&str, &str> = remote_variables
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let (source, destination) = match direction {
        Direction::Push => (&local, &remote),
        Direction::Pull => (&remote, &local),
    };

    let mut variables = Vec::new();
    for (name, value) in source {
        match destination.get(name) {
            None => variables.push(step(name, Action::Create((*value).to_owned()))),
            Some(held) if held != value => {
                variables.push(step(name, Action::Update((*value).to_owned())));
            }
            Some(_) => {}
        }
    }
    if prune {
        for name in destination
            .keys()
            .filter(|name| !source.contains_key(*name))
        {
            variables.push(step(name, Action::Delete));
        }
    }
    variables.sort_by(|left, right| left.name.cmp(&right.name));

    let mut secrets = Vec::new();
    match direction {
        Direction::Push => {
            for name in local_secrets {
                secrets.push(step(name, Action::Put));
            }
            if prune {
                for name in remote_secrets {
                    if !local_secrets.contains(name) {
                        secrets.push(step(name, Action::Delete));
                    }
                }
            }
        }
        Direction::Pull => {
            for name in remote_secrets {
                if !local_secrets.contains(name) {
                    secrets.push(step(name, Action::Missing));
                }
            }
            // Never pruned: a secret Magentos holds and the target does not
            // list is the normal case, since the target lists names only
            // for what was put there.
        }
    }
    secrets.sort_by(|left, right| left.name.cmp(&right.name));
    secrets.dedup();

    Plan { variables, secrets }
}

fn step(name: &str, action: Action) -> Step {
    Step {
        name: name.to_owned(),
        action,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn names(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_push_creates_and_updates_the_target_and_leaves_the_rest() {
        let plan = plan(
            Direction::Push,
            false,
            &vars(&[("A", "1"), ("B", "2"), ("C", "3")]),
            &[],
            &vars(&[("B", "old"), ("C", "3"), ("EXTRA", "x")]),
            &[],
        );
        assert_eq!(
            plan.variables,
            [
                step("A", Action::Create("1".into())),
                step("B", Action::Update("2".into())),
            ]
        );
    }

    #[test]
    fn a_pull_changes_magentos_and_never_the_target() {
        let plan = plan(
            Direction::Pull,
            false,
            &vars(&[("A", "mine")]),
            &[],
            &vars(&[("A", "theirs"), ("B", "new")]),
            &[],
        );
        assert_eq!(
            plan.variables,
            [
                step("A", Action::Update("theirs".into())),
                step("B", Action::Create("new".into())),
            ]
        );
    }

    #[test]
    fn nothing_is_deleted_unless_the_link_prunes() {
        let kept = plan(
            Direction::Push,
            false,
            &vars(&[]),
            &names(&[]),
            &vars(&[("GONE", "x")]),
            &names(&["OLD"]),
        );
        assert!(kept.is_empty());

        let pruned = plan(
            Direction::Push,
            true,
            &vars(&[]),
            &names(&[]),
            &vars(&[("GONE", "x")]),
            &names(&["OLD"]),
        );
        assert_eq!(pruned.variables, [step("GONE", Action::Delete)]);
        assert_eq!(pruned.secrets, [step("OLD", Action::Delete)]);
    }

    #[test]
    fn a_push_writes_every_secret_because_none_can_be_compared() {
        let plan = plan(
            Direction::Push,
            false,
            &vars(&[]),
            &names(&["TOKEN", "KEY"]),
            &vars(&[]),
            &names(&["KEY"]),
        );
        assert_eq!(
            plan.secrets,
            [step("KEY", Action::Put), step("TOKEN", Action::Put)]
        );
    }

    #[test]
    fn a_pull_only_reports_secrets_it_cannot_read() {
        let plan = plan(
            Direction::Pull,
            false,
            &vars(&[]),
            &names(&["HAVE"]),
            &vars(&[]),
            &names(&["HAVE", "WANTED"]),
        );
        assert_eq!(plan.secrets, [step("WANTED", Action::Missing)]);
    }

    #[test]
    fn a_pull_never_deletes_a_secret_even_when_pruning() {
        let plan = plan(
            Direction::Pull,
            true,
            &vars(&[]),
            &names(&["ONLY_HERE"]),
            &vars(&[]),
            &names(&[]),
        );
        assert!(plan.secrets.is_empty());
    }

    #[test]
    fn matching_sides_plan_nothing() {
        let same = vars(&[("A", "1")]);
        for direction in [Direction::Push, Direction::Pull] {
            assert!(plan(direction, true, &same, &[], &same, &[]).is_empty());
        }
    }
}
