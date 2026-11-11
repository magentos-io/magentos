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
use magentos_contracts::{
    AgentId, ChangeId, ConnectionId, CreateTaskRequest, ReleaseTaskRequest, RepositoryId,
    RequeueTaskRequest, ResourceKind, ReviewChangeRequest, TaskExternalLinkRequest, TaskId,
    capability,
};
use serde_json::Value;
use url::Url;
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
    /// Whether it counts as an intervention: an operator stepping in where
    /// the agents and the worker should have got on alone. The pilot's
    /// figure of merit is interventions per accepted change.
    pub intervention: bool,
}

/// Releases a task's current lease, the operator's way to unstick an agent.
pub const RELEASE_TASK: Spec = Spec {
    id: "io.magentos.task.release",
    title: "Release lease",
    capability: capability::TASK_RELEASE_ANY,
    danger: Danger::Confirm,
    intervention: true,
};
/// Deletes a task with its leases, changes, and tags.
pub const DELETE_TASK: Spec = Spec {
    id: "io.magentos.task.delete",
    title: "Delete task",
    capability: capability::TASK_DELETE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Sets a tag on a resource.
pub const SET_TAG: Spec = Spec {
    id: "io.magentos.tag.set",
    title: "Set tag",
    capability: capability::TAG_WRITE,
    danger: Danger::Safe,
    intervention: false,
};
/// Removes a tag from a resource.
pub const REMOVE_TAG: Spec = Spec {
    id: "io.magentos.tag.remove",
    title: "Remove tag",
    capability: capability::TAG_WRITE,
    danger: Danger::Safe,
    intervention: false,
};

/// Disables an agent: every token it holds stops working at once.
pub const DISABLE_AGENT: Spec = Spec {
    id: "io.magentos.agent.disable",
    title: "Disable agent",
    capability: capability::AGENT_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};

/// Approves a change: the worker merges it once its checks pass and the
/// repository's policy has the approvals it requires.
pub const APPROVE_CHANGE: Spec = Spec {
    id: "io.magentos.change.approve",
    title: "Approve change",
    capability: capability::CHANGE_REVIEW,
    danger: Danger::Confirm,
    intervention: true,
};
/// Rejects a change, which ends it and sends its task back to the queue.
pub const REJECT_CHANGE: Spec = Spec {
    id: "io.magentos.change.reject",
    title: "Reject change",
    capability: capability::CHANGE_REVIEW,
    danger: Danger::Confirm,
    intervention: true,
};

/// Sends a failed or blocked task back to the queue with more attempts.
pub const REQUEUE_TASK: Spec = Spec {
    id: "io.magentos.task.requeue",
    title: "Requeue task",
    capability: capability::TASK_REQUEUE,
    danger: Danger::Confirm,
    intervention: true,
};
/// Creates a task on a repository's base commit, by hand or from an issue.
pub const CREATE_TASK: Spec = Spec {
    id: "io.magentos.task.create",
    title: "Create task",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Makes a task wait on another of its project.
pub const ADD_DEPENDENCY: Spec = Spec {
    id: "io.magentos.task.depend",
    title: "Add dependency",
    capability: capability::TASK_CREATE,
    danger: Danger::Safe,
    intervention: false,
};
/// Stops a task waiting on another.
pub const REMOVE_DEPENDENCY: Spec = Spec {
    id: "io.magentos.task.undepend",
    title: "Remove dependency",
    capability: capability::TASK_CREATE,
    danger: Danger::Safe,
    intervention: false,
};
/// Sends a dead letter back to the worker once its cause is fixed.
pub const RETRY_DEAD_LETTER: Spec = Spec {
    id: "io.magentos.delivery.retry",
    title: "Retry dead letter",
    capability: capability::DELIVERY_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};

/// Every kind of operation, for help screens and palettes.
pub const CATALOG: [&Spec; 12] = [
    &CREATE_TASK,
    &ADD_DEPENDENCY,
    &REMOVE_DEPENDENCY,
    &RELEASE_TASK,
    &DELETE_TASK,
    &SET_TAG,
    &REMOVE_TAG,
    &DISABLE_AGENT,
    &APPROVE_CHANGE,
    &REJECT_CHANGE,
    &REQUEUE_TASK,
    &RETRY_DEAD_LETTER,
];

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
    /// Disable an agent and every token it holds.
    DisableAgent { agent_id: AgentId },
    /// Approve a change, with an optional note for the record.
    ApproveChange {
        change_id: ChangeId,
        note: Option<String>,
    },
    /// Reject a change, with an optional note saying what is wrong.
    RejectChange {
        change_id: ChangeId,
        note: Option<String>,
    },
    /// Send a failed or blocked task back to the queue with
    /// `extra_attempts` more claims.
    RequeueTask {
        task_id: TaskId,
        extra_attempts: u32,
    },
    /// Send a dead letter back to the worker.
    RetryDeadLetter { delivery_id: Uuid },
    /// Make `task_id` wait until `depends_on` completes.
    AddDependency { task_id: TaskId, depends_on: TaskId },
    /// Stop `task_id` waiting on `depends_on`.
    RemoveDependency { task_id: TaskId, depends_on: TaskId },
    /// Create a task on `base_sha` of a repository, mirroring `issue` if any.
    CreateTask {
        repository_id: RepositoryId,
        title: String,
        base_sha: String,
        issue: Option<IssueLink>,
    },
}

/// The tracker issue a new task mirrors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IssueLink {
    /// Connection the tracker is read through.
    pub connection_id: ConnectionId,
    /// The issue's identifier in the tracker, such as `acme/app#42`.
    pub external_id: String,
    /// The issue's page.
    pub url: Option<Url>,
}

impl Operation {
    /// What kind of operation this is.
    pub fn spec(&self) -> &'static Spec {
        match self {
            Self::ReleaseTask { .. } => &RELEASE_TASK,
            Self::DeleteTask { .. } => &DELETE_TASK,
            Self::SetTag { .. } => &SET_TAG,
            Self::RemoveTag { .. } => &REMOVE_TAG,
            Self::DisableAgent { .. } => &DISABLE_AGENT,
            Self::ApproveChange { .. } => &APPROVE_CHANGE,
            Self::RejectChange { .. } => &REJECT_CHANGE,
            Self::RequeueTask { .. } => &REQUEUE_TASK,
            Self::RetryDeadLetter { .. } => &RETRY_DEAD_LETTER,
            Self::CreateTask { .. } => &CREATE_TASK,
            Self::AddDependency { .. } => &ADD_DEPENDENCY,
            Self::RemoveDependency { .. } => &REMOVE_DEPENDENCY,
        }
    }

    /// A fresh idempotency key for one attempt from `surface`, such as
    /// `tui-io.magentos.task.release-<uuid>`. Reuse it to retry the attempt.
    pub fn new_key(&self, surface: &str) -> String {
        idempotency_key(None, &format!("{surface}-{}", self.spec().id))
    }

    /// The `magentos` command that makes the same request, for surfaces
    /// that show how to do it from a shell; `None` where the CLI has none.
    pub fn command(&self) -> Option<String> {
        match self {
            Self::ReleaseTask {
                task_id,
                lease_epoch,
            } => Some(format!(
                "magentos tasks release --task-id {} --lease-epoch {lease_epoch}",
                task_id.0
            )),
            Self::DisableAgent { agent_id } => {
                Some(format!("magentos agents disable --agent-id {}", agent_id.0))
            }
            Self::ApproveChange { change_id, note } | Self::RejectChange { change_id, note } => {
                let verb = if matches!(self, Self::ApproveChange { .. }) {
                    "approve"
                } else {
                    "reject"
                };
                let note = note
                    .as_deref()
                    .map(|note| format!(" --note {}", quoted(note)))
                    .unwrap_or_default();
                Some(format!(
                    "magentos changes {verb} --change-id {}{note}",
                    change_id.0
                ))
            }
            Self::RequeueTask {
                task_id,
                extra_attempts,
            } => Some(format!(
                "magentos tasks requeue --task-id {} --extra-attempts {extra_attempts}",
                task_id.0
            )),
            Self::RetryDeadLetter { delivery_id } => Some(format!(
                "magentos dead-letters retry --delivery-id {delivery_id}"
            )),
            Self::AddDependency {
                task_id,
                depends_on,
            }
            | Self::RemoveDependency {
                task_id,
                depends_on,
            } => {
                let verb = if matches!(self, Self::AddDependency { .. }) {
                    "depend"
                } else {
                    "undepend"
                };
                Some(format!(
                    "magentos tasks {verb} --task-id {} --on {}",
                    task_id.0, depends_on.0
                ))
            }
            Self::CreateTask {
                repository_id,
                title,
                base_sha,
                issue,
            } => {
                let mut command = format!(
                    "magentos tasks create --repository-id {} --title {} --base-sha {base_sha}",
                    repository_id.0,
                    quoted(title)
                );
                if let Some(issue) = issue {
                    command.push_str(&format!(
                        " --external-connection-id {} --external-id {}",
                        issue.connection_id.0,
                        quoted(&issue.external_id)
                    ));
                    if let Some(url) = &issue.url {
                        command.push_str(&format!(" --external-url {}", quoted(url.as_str())));
                    }
                }
                Some(command)
            }
            Self::DeleteTask { .. } | Self::SetTag { .. } | Self::RemoveTag { .. } => None,
        }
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
            Self::DisableAgent { agent_id } => json(api.disable_agent(*agent_id, key).await),
            Self::ApproveChange { change_id, note } => {
                let request = ReviewChangeRequest { note: note.clone() };
                json(api.approve_change(*change_id, &request, key).await)
            }
            Self::RejectChange { change_id, note } => {
                let request = ReviewChangeRequest { note: note.clone() };
                json(api.reject_change(*change_id, &request, key).await)
            }
            Self::RequeueTask {
                task_id,
                extra_attempts,
            } => {
                let request = RequeueTaskRequest {
                    extra_attempts: *extra_attempts,
                };
                json(api.requeue_task(*task_id, &request, key).await)
            }
            Self::RetryDeadLetter { delivery_id } => {
                json(api.retry_dead_letter(*delivery_id, key).await)
            }
            Self::AddDependency {
                task_id,
                depends_on,
            } => json(api.add_dependency(*task_id, *depends_on, key).await),
            Self::RemoveDependency {
                task_id,
                depends_on,
            } => json(api.remove_dependency(*task_id, *depends_on, key).await),
            Self::CreateTask {
                repository_id,
                title,
                base_sha,
                issue,
            } => {
                let request = CreateTaskRequest {
                    repository_id: *repository_id,
                    title: title.clone(),
                    base_sha: base_sha.clone(),
                    external_link: issue.as_ref().map(|issue| TaskExternalLinkRequest {
                        connection_id: issue.connection_id,
                        external_id: issue.external_id.clone(),
                        url: issue.url.clone(),
                    }),
                };
                json(api.create_task(&request, key).await)
            }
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
            Self::DisableAgent { agent_id } => {
                write!(formatter, "disable agent {} and its tokens", agent_id.0)
            }
            Self::ApproveChange { change_id, .. } => {
                write!(formatter, "approve change {}", change_id.0)
            }
            Self::RejectChange { change_id, .. } => {
                write!(formatter, "reject change {}", change_id.0)
            }
            Self::RequeueTask {
                task_id,
                extra_attempts,
            } => write!(
                formatter,
                "requeue task {} with {extra_attempts} more attempt{}",
                task_id.0,
                if *extra_attempts == 1 { "" } else { "s" }
            ),
            Self::RetryDeadLetter { delivery_id } => {
                write!(
                    formatter,
                    "send dead letter {delivery_id} back to the worker"
                )
            }
            Self::AddDependency {
                task_id,
                depends_on,
            } => write!(
                formatter,
                "make task {} wait until task {} completes",
                task_id.0, depends_on.0
            ),
            Self::RemoveDependency {
                task_id,
                depends_on,
            } => write!(
                formatter,
                "stop task {} waiting on task {}",
                task_id.0, depends_on.0
            ),
            Self::CreateTask { title, issue, .. } => match issue {
                Some(issue) => write!(
                    formatter,
                    "create task {title:?} from {}",
                    issue.external_id
                ),
                None => write!(formatter, "create task {title:?}"),
            },
        }
    }
}

/// `text` in single quotes, safe to paste into a POSIX shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn json<T: serde::Serialize>(result: Result<T, ApiError>) -> Result<Value, ApiError> {
    result.map(|value| serde_json::to_value(value).expect("API answers always serialize"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{CATALOG, Danger, Operation};
    use magentos_contracts::{ChangeId, ConnectionId, RepositoryId, TaskId};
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

    #[test]
    fn a_release_names_the_cli_command_that_makes_the_same_request() {
        let release = Operation::ReleaseTask {
            task_id: TaskId(Uuid::nil()),
            lease_epoch: 2,
        };

        assert_eq!(
            release.command().as_deref(),
            Some(
                "magentos tasks release --task-id 00000000-0000-0000-0000-000000000000 --lease-epoch 2"
            )
        );
        assert!(release.spec().intervention);
    }

    #[test]
    fn a_review_names_its_command_with_the_note_quoted_for_a_shell() {
        let approve = Operation::ApproveChange {
            change_id: ChangeId(Uuid::nil()),
            note: Some("it's fine".to_owned()),
        };
        let reject = Operation::RejectChange {
            change_id: ChangeId(Uuid::nil()),
            note: None,
        };

        assert_eq!(
            approve.command().as_deref(),
            Some(
                "magentos changes approve --change-id 00000000-0000-0000-0000-000000000000 \
                 --note 'it'\\''s fine'"
            )
        );
        assert_eq!(
            reject.command().as_deref(),
            Some("magentos changes reject --change-id 00000000-0000-0000-0000-000000000000")
        );
        assert!(approve.spec().intervention && reject.spec().intervention);
    }

    #[test]
    fn an_imported_issue_names_its_link_in_the_command() {
        let create = Operation::CreateTask {
            repository_id: RepositoryId(Uuid::nil()),
            title: "Fix the login".to_owned(),
            base_sha: "a".repeat(40),
            issue: Some(super::IssueLink {
                connection_id: ConnectionId(Uuid::nil()),
                external_id: "acme/app#42".to_owned(),
                url: None,
            }),
        };

        let command = create.command().unwrap();

        assert!(command.contains("--title 'Fix the login'"), "{command}");
        assert!(command.contains("--external-id 'acme/app#42'"), "{command}");
        assert!(!create.spec().intervention);
    }
}
