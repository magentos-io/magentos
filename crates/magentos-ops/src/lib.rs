//! The operations Magentos front ends offer, each defined once.
//!
//! A front end, whether the CLI, the terminal UI, or a future desktop app,
//! turns a user's intent into an [`Operation`] and runs it. The operation
//! carries what every surface must agree on: its stable name, the capability
//! `GET /v1/me` must list for it, how much confirmation it needs, and the one
//! API call it makes. Surfaces differ only in how they ask and how they show
//! the outcome.

use std::fmt;

use magentos_client::{ApiClient, ApiError, idempotency_key};
use magentos_contracts::{ReleaseTaskRequest, ResourceKind, TaskId, capability};
use serde_json::Value;
use uuid::Uuid;

/// How much a front end must confirm before running an operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Danger {
    /// Easily undone, such as setting a tag: run it at once.
    Safe,
    /// Disrupts someone's work, such as taking a task from an agent: ask first.
    Confirm,
    /// Cannot be undone, such as deleting: ask, naming what is lost.
    Destructive,
}

/// What every surface knows about one kind of operation.
#[derive(Debug, Eq, PartialEq)]
pub struct Spec {
    /// Stable name in the `io.magentos` namespace.
    pub id: &'static str,
    /// Short imperative title, such as `Release lease`.
    pub title: &'static str,
    /// Capability `GET /v1/me` must list for the caller to be offered it.
    pub capability: &'static str,
    /// Confirmation the operation needs.
    pub danger: Danger,
}

/// Releases a task's current lease, the operator's way to unstick an agent.
pub const RELEASE_TASK: Spec = Spec {
    id: "io.magentos.task.release",
    title: "Release lease",
    capability: capability::TASK_RELEASE_ANY,
    danger: Danger::Confirm,
};
/// Deletes a task with its leases, changes, and tags.
pub const DELETE_TASK: Spec = Spec {
    id: "io.magentos.task.delete",
    title: "Delete task",
    capability: capability::TASK_DELETE,
    danger: Danger::Destructive,
};
/// Sets a tag on a resource.
pub const SET_TAG: Spec = Spec {
    id: "io.magentos.tag.set",
    title: "Set tag",
    capability: capability::TAG_WRITE,
    danger: Danger::Safe,
};
/// Removes a tag from a resource.
pub const REMOVE_TAG: Spec = Spec {
    id: "io.magentos.tag.remove",
    title: "Remove tag",
    capability: capability::TAG_WRITE,
    danger: Danger::Safe,
};

/// Every kind of operation, for help screens and palettes.
pub const CATALOG: [&Spec; 4] = [&RELEASE_TASK, &DELETE_TASK, &SET_TAG, &REMOVE_TAG];

/// One operation with its arguments, ready to run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    /// Release the lease of `task_id` whose epoch is `lease_epoch`. The epoch
    /// fences the release, so a stale view cannot release a newer holder.
    ReleaseTask { task_id: TaskId, lease_epoch: i64 },
    /// Delete a task.
    DeleteTask { task_id: TaskId },
    /// Set `key` to `value` on a resource; an empty value sets a bare tag.
    SetTag {
        resource: ResourceKind,
        id: Uuid,
        key: String,
        value: String,
    },
    /// Remove `key` from a resource.
    RemoveTag {
        resource: ResourceKind,
        id: Uuid,
        key: String,
    },
}

impl Operation {
    /// What kind of operation this is.
    pub fn spec(&self) -> &'static Spec {
        match self {
            Self::ReleaseTask { .. } => &RELEASE_TASK,
            Self::DeleteTask { .. } => &DELETE_TASK,
            Self::SetTag { .. } => &SET_TAG,
            Self::RemoveTag { .. } => &REMOVE_TAG,
        }
    }

    /// A fresh idempotency key for one attempt from `surface`, such as
    /// `tui-io.magentos.task.release-<uuid>`. Reuse it to retry the attempt.
    pub fn new_key(&self, surface: &str) -> String {
        idempotency_key(None, &format!("{surface}-{}", self.spec().id))
    }

    /// Runs the operation under `key` and returns the API's answer.
    pub async fn run(&self, api: &ApiClient, key: &str) -> Result<Value, ApiError> {
        match self {
            Self::ReleaseTask {
                task_id,
                lease_epoch,
            } => {
                let request = ReleaseTaskRequest {
                    lease_epoch: *lease_epoch,
                };
                json(api.release_task(*task_id, &request, key).await)
            }
            Self::DeleteTask { task_id } => json(api.delete_task(*task_id, key).await),
            Self::SetTag {
                resource,
                id,
                key: tag,
                value,
            } => json(api.set_tag(*resource, *id, tag, value, key).await),
            Self::RemoveTag {
                resource,
                id,
                key: tag,
            } => json(api.remove_tag(*resource, *id, tag, key).await),
        }
    }
}

/// One line naming the operation and its target, for confirmations and logs.
impl fmt::Display for Operation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReleaseTask {
                task_id,
                lease_epoch,
            } => write!(
                formatter,
                "release the lease on task {} (epoch {lease_epoch})",
                task_id.0
            ),
            Self::DeleteTask { task_id } => write!(formatter, "delete task {}", task_id.0),
            Self::SetTag {
                resource,
                id,
                key,
                value,
            } if value.is_empty() => {
                write!(
                    formatter,
                    "tag {} {id} with {key}",
                    resource.aggregate_type()
                )
            }
            Self::SetTag {
                resource,
                id,
                key,
                value,
            } => write!(
                formatter,
                "tag {} {id} with {key}={value}",
                resource.aggregate_type()
            ),
            Self::RemoveTag { resource, id, key } => write!(
                formatter,
                "remove tag {key} from {} {id}",
                resource.aggregate_type()
            ),
        }
    }
}

fn json<T: serde::Serialize>(result: Result<T, ApiError>) -> Result<Value, ApiError> {
    result.map(|value| serde_json::to_value(value).expect("API answers always serialize"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{CATALOG, Danger, Operation};
    use magentos_contracts::TaskId;
    use uuid::Uuid;

    #[test]
    fn operation_names_are_unique_and_namespaced() {
        let ids: HashSet<_> = CATALOG.iter().map(|spec| spec.id).collect();

        assert_eq!(ids.len(), CATALOG.len());
        for spec in CATALOG {
            assert!(spec.id.starts_with("io.magentos."), "{}", spec.id);
            assert!(spec.capability.starts_with("io.magentos."), "{}", spec.id);
        }
    }

    #[test]
    fn deleting_needs_the_strongest_confirmation() {
        let delete = Operation::DeleteTask {
            task_id: TaskId(Uuid::nil()),
        };

        assert_eq!(delete.spec().danger, Danger::Destructive);
        assert_eq!(
            delete.to_string(),
            "delete task 00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn keys_name_the_surface_and_operation_and_differ_per_attempt() {
        let release = Operation::ReleaseTask {
            task_id: TaskId(Uuid::nil()),
            lease_epoch: 2,
        };
        let key = release.new_key("tui");

        assert!(key.starts_with("tui-io.magentos.task.release-"), "{key}");
        assert_ne!(key, release.new_key("tui"));
    }
}
