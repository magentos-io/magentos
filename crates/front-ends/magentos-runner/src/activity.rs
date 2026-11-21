//! Whether a session did something since the last look.
//!
//! Three signals count: a new commit, a change in the worktree's files, and
//! new output from the harness. Output alone can come from a model looping on
//! itself, which is why the lease keeper also caps the time per task.

/// What the session looked like at the last sample.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityProbe {
    seen: Option<Sample>,
}

/// One look at the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    /// The worktree's head commit.
    pub head: String,
    /// A digest of its uncommitted changes.
    pub changes: u64,
    /// Non-blank lines the harness printed so far.
    pub output_lines: u64,
}

impl ActivityProbe {
    /// Records `sample` and says whether anything moved since the previous
    /// one. The first sample is the baseline.
    pub fn observe(&mut self, sample: Sample) -> bool {
        let moved = self.seen.as_ref().is_some_and(|seen| *seen != sample);
        self.seen = Some(sample);
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(head: &str, changes: u64, output_lines: u64) -> Sample {
        Sample {
            head: head.to_owned(),
            changes,
            output_lines,
        }
    }

    #[test]
    fn a_commit_an_edit_or_output_is_activity() {
        let mut probe = ActivityProbe::default();

        assert!(!probe.observe(sample("a", 1, 0)));
        assert!(!probe.observe(sample("a", 1, 0)));
        assert!(probe.observe(sample("a", 1, 4)));
        assert!(probe.observe(sample("a", 2, 4)));
        assert!(probe.observe(sample("b", 2, 4)));
        assert!(!probe.observe(sample("b", 2, 4)));
    }
}
