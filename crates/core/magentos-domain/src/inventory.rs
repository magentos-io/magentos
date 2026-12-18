//! What the Inventory's kinds share: one winner per name among the items
//! assigned to the nodes a task belongs to. Pure, no I/O.

use std::collections::{BTreeMap, btree_map::Entry};

/// An item assigned at a scope, under a name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Assigned<T, S> {
    /// The item.
    pub item: T,
    /// The name it competes under.
    pub name: String,
    /// What it was assigned to; a greater scope is a more specific one.
    pub scope: S,
    /// Whether no other assignment may replace it.
    pub locked: bool,
}

/// The winner of a name, and the candidates it beat.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resolved<T, S> {
    /// What the task receives.
    pub winner: Assigned<T, S>,
    /// The others of the same name, the most specific first.
    pub shadowed: Vec<Assigned<T, S>>,
}

/// One winner per name: a `locked` candidate always wins; otherwise the
/// greatest (most specific) scope. At equal scope the first one stays (for
/// instructions, the database allows one per name and node; for skills, it is
/// the same skill). The losers stay in `shadowed`, for the console to show.
pub fn resolve_by_name<T, S: Ord + Copy>(
    candidates: impl IntoIterator<Item = Assigned<T, S>>,
) -> BTreeMap<String, Resolved<T, S>> {
    let mut resolved: BTreeMap<String, Resolved<T, S>> = BTreeMap::new();
    for candidate in candidates {
        match resolved.entry(candidate.name.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Resolved {
                    winner: candidate,
                    shadowed: Vec::new(),
                });
            }
            Entry::Occupied(mut entry) => {
                let held = &entry.get().winner;
                let takes_over = !held.locked && (candidate.locked || candidate.scope > held.scope);
                let entry = entry.get_mut();
                if takes_over {
                    let beaten = std::mem::replace(&mut entry.winner, candidate);
                    entry.shadowed.push(beaten);
                } else {
                    entry.shadowed.push(candidate);
                }
            }
        }
    }
    for entry in resolved.values_mut() {
        entry
            .shadowed
            .sort_by_key(|lost| std::cmp::Reverse(lost.scope));
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assigned(name: &str, scope: u8, locked: bool) -> Assigned<u8, u8> {
        Assigned {
            item: scope,
            name: name.to_owned(),
            scope,
            locked,
        }
    }

    #[test]
    fn a_lock_beats_any_scope_and_losers_are_kept_most_specific_first() {
        let all = [
            assigned("a", 1, false),
            assigned("a", 0, true),
            assigned("a", 3, false),
            assigned("a", 2, false),
        ];
        for rotation in 0..all.len() {
            let mut rotated = all.to_vec();
            rotated.rotate_left(rotation);
            let resolved = resolve_by_name(rotated);
            let a = &resolved["a"];
            assert_eq!((a.winner.scope, a.winner.locked), (0, true));
            let order: Vec<_> = a.shadowed.iter().map(|lost| lost.scope).collect();
            assert_eq!(order, [3, 2, 1]);
        }
    }
}
