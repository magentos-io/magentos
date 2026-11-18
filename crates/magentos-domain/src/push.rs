//! What the Git proxy accepts in a push.
//!
//! An agent may write one branch only: the [`task_branch`] of the lease it
//! holds. These rules are pure; the API reads the lease, Git reads the commits.

use magentos_contracts::{TaskId, parse_task_branch, task_branch};
use thiserror::Error;

const BRANCH_PREFIX: &str = "refs/heads/";

/// One ref a push asks to change, as `git receive-pack` reads it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefUpdate {
    /// The commit the client believes the ref points at, zeros when creating it.
    pub old: String,
    /// The commit the ref should point at, zeros when deleting it.
    pub new: String,
    /// The full ref name, such as `refs/heads/magentos/<task>-e<epoch>`.
    pub name: String,
}

impl RefUpdate {
    /// Whether the update deletes the ref.
    pub fn is_deletion(&self) -> bool {
        is_zero(&self.new)
    }
}

/// Why the proxy refuses a push. The message is shown to the agent by Git.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum PushRefusal {
    /// The push changes no ref.
    #[error("the push changes no branch")]
    NoUpdates,
    /// The push changes more than one ref.
    #[error("push one branch at a time: the branch of the task lease you hold")]
    SeveralRefs,
    /// The ref is not the branch of a task lease.
    #[error("{0} is not a task branch; push to magentos/<task_id>-e<lease_epoch>")]
    NotTaskBranch(String),
    /// The ref is the branch of another lease.
    #[error("{name} is not the branch of your lease; push to {expected}")]
    OtherLease {
        /// The ref the push names.
        name: String,
        /// The ref of the lease the agent holds.
        expected: String,
    },
    /// The push deletes the ref.
    #[error("a task branch cannot be deleted through Magentos")]
    Deletion,
    /// The pushed commit does not descend from the task's base commit.
    #[error("{commit} does not descend from the task's base commit {base_sha}")]
    BaseNotAncestor {
        /// The pushed commit.
        commit: String,
        /// The task's base commit.
        base_sha: String,
    },
    /// The push changes a path outside the task's scope.
    #[error("{0} is outside the scope of the task")]
    OutOfScope(String),
}

/// The full ref of the branch an agent writes under one lease.
pub fn task_ref(task_id: TaskId, lease_epoch: i64) -> String {
    format!("{BRANCH_PREFIX}{}", task_branch(task_id, lease_epoch))
}

/// The lease a push targets, read from its single ref update, before anything
/// is received. The caller then checks that the agent holds that lease.
pub fn push_target(updates: &[RefUpdate]) -> Result<(TaskId, i64), PushRefusal> {
    let update = single(updates)?;
    let lease = update
        .name
        .strip_prefix(BRANCH_PREFIX)
        .and_then(parse_task_branch)
        .ok_or_else(|| PushRefusal::NotTaskBranch(update.name.clone()))?;
    if update.is_deletion() {
        return Err(PushRefusal::Deletion);
    }
    Ok(lease)
}

/// Checks that a push changes exactly the branch of the lease the agent holds,
/// and returns that update. A forced update of that branch is allowed: it
/// belongs to one lease, and a later run of the same lease replaces it.
pub fn evaluate_push(
    updates: &[RefUpdate],
    task_id: TaskId,
    lease_epoch: i64,
) -> Result<&RefUpdate, PushRefusal> {
    let update = single(updates)?;
    let expected = task_ref(task_id, lease_epoch);
    if update.name != expected {
        return Err(match update.name.strip_prefix(BRANCH_PREFIX) {
            Some(branch) if parse_task_branch(branch).is_some() => PushRefusal::OtherLease {
                name: update.name.clone(),
                expected,
            },
            _ => PushRefusal::NotTaskBranch(update.name.clone()),
        });
    }
    if update.is_deletion() {
        return Err(PushRefusal::Deletion);
    }
    Ok(update)
}

/// Checks the paths a push changes against the task's scope.
///
/// Tasks carry no scope yet, so every path is accepted; the per-task scope
/// will be enforced here, before the push reaches the Git host.
pub fn check_scope<'a>(_paths: impl IntoIterator<Item = &'a str>) -> Result<(), PushRefusal> {
    Ok(())
}

fn single(updates: &[RefUpdate]) -> Result<&RefUpdate, PushRefusal> {
    match updates {
        [] => Err(PushRefusal::NoUpdates),
        [update] => Ok(update),
        _ => Err(PushRefusal::SeveralRefs),
    }
}

fn is_zero(sha: &str) -> bool {
    !sha.is_empty() && sha.bytes().all(|byte| byte == b'0')
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    const ZERO: &str = "0000000000000000000000000000000000000000";
    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn task() -> TaskId {
        TaskId(Uuid::from_u128(0x3f2a))
    }

    fn update(old: &str, new: &str, name: &str) -> RefUpdate {
        RefUpdate {
            old: old.to_owned(),
            new: new.to_owned(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn the_branch_of_the_lease_is_accepted() {
        let created = [update(ZERO, A, &task_ref(task(), 2))];
        let forced = [update(B, A, &task_ref(task(), 2))];

        assert_eq!(push_target(&created), Ok((task(), 2)));
        assert_eq!(evaluate_push(&created, task(), 2), Ok(&created[0]));
        assert_eq!(evaluate_push(&forced, task(), 2), Ok(&forced[0]));
    }

    #[test]
    fn a_push_changes_exactly_one_branch() {
        let name = task_ref(task(), 2);
        let two = [update(ZERO, A, &name), update(ZERO, B, "refs/heads/main")];

        assert_eq!(push_target(&[]), Err(PushRefusal::NoUpdates));
        assert_eq!(push_target(&two), Err(PushRefusal::SeveralRefs));
        assert_eq!(
            evaluate_push(&two, task(), 2),
            Err(PushRefusal::SeveralRefs)
        );
    }

    #[test]
    fn other_refs_are_refused() {
        let branch = task_branch(task(), 2);
        for name in [
            "refs/heads/main".to_owned(),
            "refs/tags/v1".to_owned(),
            format!("refs/tags/{branch}"),
            branch.clone(),
            format!("refs/heads/{branch}/x"),
        ] {
            let push = [update(ZERO, A, &name)];
            assert_eq!(
                push_target(&push),
                Err(PushRefusal::NotTaskBranch(name.clone()))
            );
            assert_eq!(
                evaluate_push(&push, task(), 2),
                Err(PushRefusal::NotTaskBranch(name))
            );
        }
    }

    #[test]
    fn the_branch_of_another_lease_is_refused() {
        let other_task = TaskId(Uuid::from_u128(0x3f2b));
        for name in [
            task_ref(task(), 1),
            task_ref(task(), 3),
            task_ref(other_task, 2),
        ] {
            assert_eq!(
                evaluate_push(&[update(ZERO, A, &name)], task(), 2),
                Err(PushRefusal::OtherLease {
                    name,
                    expected: task_ref(task(), 2),
                })
            );
        }
    }

    #[test]
    fn a_task_branch_cannot_be_deleted() {
        let push = [update(A, ZERO, &task_ref(task(), 2))];

        assert_eq!(push_target(&push), Err(PushRefusal::Deletion));
        assert_eq!(evaluate_push(&push, task(), 2), Err(PushRefusal::Deletion));
    }

    #[test]
    fn every_path_is_in_scope_until_tasks_carry_one() {
        assert_eq!(
            check_scope([".github/workflows/ci.yml", "src/lib.rs"]),
            Ok(())
        );
    }
}
