use std::collections::BTreeMap;

use sha2::{Digest as _, Sha256};

use crate::{CryptoError, Digest};

/// A sorted map from key to the digest of its entry, with a root that changes
/// when anything does. Two parties holding the same root hold the same set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    entries: BTreeMap<String, Digest>,
}

/// One step from one manifest to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// The key is new or its entry changed.
    Put(String, Digest),
    /// The key is gone.
    Remove(String),
}

/// How to get from the manifest with root `from` to the one with root `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    /// The root this applies to.
    pub from: Digest,
    /// The root it leads to; checked after applying.
    pub to: Digest,
    /// The steps.
    pub ops: Vec<Op>,
}

impl Manifest {
    /// A manifest of the given entries.
    pub fn new(entries: impl IntoIterator<Item = (String, Digest)>) -> Self {
        Self {
            entries: entries.into_iter().collect(),
        }
    }

    /// The entries.
    pub fn entries(&self) -> &BTreeMap<String, Digest> {
        &self.entries
    }

    /// A hash of every key and digest, in order, each length-prefixed.
    pub fn root(&self) -> Digest {
        let mut hash = Sha256::new();
        for (key, digest) in &self.entries {
            hash.update(u32::try_from(key.len()).unwrap_or(u32::MAX).to_be_bytes());
            hash.update(key.as_bytes());
            hash.update(digest.0);
        }
        Digest(hash.finalize().into())
    }

    /// What turns `self` into `target`.
    pub fn diff(&self, target: &Self) -> Delta {
        let mut ops = Vec::new();
        for (key, digest) in &target.entries {
            if self.entries.get(key) != Some(digest) {
                ops.push(Op::Put(key.clone(), *digest));
            }
        }
        for key in self.entries.keys() {
            if !target.entries.contains_key(key) {
                ops.push(Op::Remove(key.clone()));
            }
        }
        Delta {
            from: self.root(),
            to: target.root(),
            ops,
        }
    }

    /// Applies a delta and checks that the result has the root it promised;
    /// otherwise nothing changes and the caller asks for a snapshot.
    pub fn apply(&mut self, delta: &Delta) -> Result<(), CryptoError> {
        if delta.from != self.root() {
            return Err(CryptoError::RootMismatch);
        }
        let mut next = self.entries.clone();
        for op in &delta.ops {
            match op {
                Op::Put(key, digest) => {
                    next.insert(key.clone(), *digest);
                }
                Op::Remove(key) => {
                    next.remove(key);
                }
            }
        }
        let next = Self { entries: next };
        if next.root() != delta.to {
            return Err(CryptoError::RootMismatch);
        }
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(pairs: &[(&str, u8)]) -> Manifest {
        Manifest::new(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), Digest([*v; 32]))),
        )
    }

    #[test]
    fn applying_a_diff_reaches_the_target_root() {
        let cases = [
            (manifest(&[]), manifest(&[("A", 1)])),
            (
                manifest(&[("A", 1), ("B", 2)]),
                manifest(&[("B", 3), ("C", 4)]),
            ),
            (manifest(&[("A", 1)]), manifest(&[])),
            (manifest(&[("A", 1)]), manifest(&[("A", 1)])),
        ];
        for (from, to) in cases {
            let mut held = from.clone();
            held.apply(&from.diff(&to)).unwrap();
            assert_eq!(held.root(), to.root());
        }
    }

    #[test]
    fn a_tampered_or_misplaced_delta_changes_nothing() {
        let from = manifest(&[("A", 1)]);
        let to = manifest(&[("A", 2)]);
        let mut tampered = from.diff(&to);
        tampered.ops = vec![Op::Put("A".into(), Digest([9; 32]))];
        let mut held = from.clone();
        assert_eq!(held.apply(&tampered), Err(CryptoError::RootMismatch));
        assert_eq!(held, from);

        let mut other = manifest(&[("Z", 1)]);
        assert_eq!(other.apply(&from.diff(&to)), Err(CryptoError::RootMismatch));
    }

    #[test]
    fn root_is_order_independent_but_key_sensitive() {
        assert_eq!(
            manifest(&[("A", 1), ("B", 2)]).root(),
            manifest(&[("B", 2), ("A", 1)]).root()
        );
        assert_ne!(manifest(&[("A", 1)]).root(), manifest(&[("B", 1)]).root());
    }
}
