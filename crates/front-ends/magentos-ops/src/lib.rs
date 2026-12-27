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
    AgentCommand, AgentCommandRequest, AgentId, AnswerDecisionRequest, AnswerProposalRequest,
    ChangeId, ConnectionId, ControlRequest, CreateAccountRequest, CreateGroupRequest,
    CreateOrganizationRequest, CreateProjectRequest, CreateRepositoryRequest,
    CreateRoleBindingRequest, CreateRoleRequest, CreateSyncLinkRequest, CreateTaskRequest,
    DelegationSetting, DocumentKind, EnvironmentChangeId, EnvironmentName, GrantRequest, GroupId,
    InstructionAssignment, MaterializeFeatureRequest, MoveGroupRequest, MoveProjectRequest,
    MoveRepositoryRequest, OrganizationId, ProjectId, ProjectOwner, PutEnvironmentRequest,
    ReleaseTaskRequest, RepositoryId, RequestAnswer, RequeueTaskRequest, ResourceKind,
    ReviewChangeRequest, RoleBindingId, RoleId, RoleRef, RollbackDocumentRequest, RunnerHostId,
    SaveDocumentRequest, Scope, SecretExposure, SecretName, SecretScope, SendMessageRequest,
    SetDocumentStatusRequest, SetKitSettingsRequest, SetSecretRequest, SetVariableRequest,
    SplitTaskRequest, StartFlowRequest, SyncLinkId, TaskExternalLinkRequest, TaskId,
    UpdateProjectRequest, UpdateRepositoryRequest, UpdateRoleRequest, UpdateTaskRequest, UserId,
    capability,
};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

fn verb(command: AgentCommand) -> &'static str {
    match command {
        AgentCommand::Drain => "drain",
        AgentCommand::Resume => "resume",
    }
}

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
/// Sets a secret of an organisation, a user, or a project, which the agents
/// working on its tasks receive.
pub const SET_SECRET: Spec = Spec {
    id: "io.magentos.secret.set",
    title: "Set secret",
    capability: capability::SECRET_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes a secret and every version of its value.
pub const DELETE_SECRET: Spec = Spec {
    id: "io.magentos.secret.delete",
    title: "Delete secret",
    capability: capability::SECRET_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};

/// Sets a variable, a value that is not secret, which the agents working on
/// the scope's tasks receive.
pub const SET_VARIABLE: Spec = Spec {
    id: "io.magentos.variable.set",
    title: "Set variable",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes a variable.
pub const DELETE_VARIABLE: Spec = Spec {
    id: "io.magentos.variable.delete",
    title: "Delete variable",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Creates an environment, or changes what agents may do with it.
pub const PUT_ENVIRONMENT: Spec = Spec {
    id: "io.magentos.environment.put",
    title: "Save environment",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Returns an environment's settings and variables to an earlier revision.
pub const ROLLBACK_ENVIRONMENT: Spec = Spec {
    id: "io.magentos.environment.rollback",
    title: "Roll back environment",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Saves a revision of a versioned document.
pub const SAVE_DOCUMENT: Spec = Spec {
    id: "io.magentos.document.save",
    title: "Save document",
    capability: capability::DOCUMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Restores a document to an earlier revision, as a new one.
pub const ROLLBACK_DOCUMENT: Spec = Spec {
    id: "io.magentos.document.rollback",
    title: "Roll back document",
    capability: capability::DOCUMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Approves a document's revision, or sends it back to draft.
pub const SET_DOCUMENT_STATUS: Spec = Spec {
    id: "io.magentos.document.status",
    title: "Approve or draft document",
    capability: capability::DOCUMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Accepts or rejects a revision an agent proposed.
pub const ANSWER_DOCUMENT_PROPOSAL: Spec = Spec {
    id: "io.magentos.document.proposal.answer",
    title: "Answer document proposal",
    capability: capability::DOCUMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Starts a flow on a task.
pub const START_FLOW: Spec = Spec {
    id: "io.magentos.flow.start",
    title: "Start flow",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Approves the step a flow waits for.
pub const APPROVE_FLOW_STEP: Spec = Spec {
    id: "io.magentos.flow.approve",
    title: "Approve flow step",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Splits a task into subtasks within the limits.
pub const SPLIT_TASK: Spec = Spec {
    id: "io.magentos.task.split",
    title: "Split task",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Accepts or rejects a split an agent proposed.
pub const ANSWER_SPLIT_PROPOSAL: Spec = Spec {
    id: "io.magentos.task.split.answer",
    title: "Answer split proposal",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Turns an approved feature brief into tasks.
pub const MATERIALIZE_FEATURE: Spec = Spec {
    id: "io.magentos.feature.materialize",
    title: "Materialize feature",
    capability: capability::TASK_CREATE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Answers one decision of a feature brief.
pub const ANSWER_FEATURE_DECISION: Spec = Spec {
    id: "io.magentos.feature.answer",
    title: "Answer feature decision",
    capability: capability::DOCUMENT_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Applies a change an agent proposed to an environment.
pub const APPROVE_ENVIRONMENT_CHANGE: Spec = Spec {
    id: "io.magentos.environment.change.approve",
    title: "Approve environment change",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Declines a change an agent proposed to an environment.
pub const REJECT_ENVIRONMENT_CHANGE: Spec = Spec {
    id: "io.magentos.environment.change.reject",
    title: "Reject environment change",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Trusts a runner host, or stops: only a trusted host's signature lets the
/// server seal secrets to a key its runner made.
pub const TRUST_RUNNER_HOST: Spec = Spec {
    id: "io.magentos.runner_host.trust",
    title: "Trust runner host",
    capability: capability::AGENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Links an environment to a repository of an external platform.
pub const CREATE_SYNC_LINK: Spec = Spec {
    id: "io.magentos.environment.sync_link.create",
    title: "Create sync link",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Removes a sync link; the platform keeps what it holds.
pub const DELETE_SYNC_LINK: Spec = Spec {
    id: "io.magentos.environment.sync_link.delete",
    title: "Delete sync link",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Mirrors an environment to or from its platform, as its link says.
pub const RUN_SYNC_LINK: Spec = Spec {
    id: "io.magentos.environment.sync_link.run",
    title: "Run sync link",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes an environment with its variables and secrets.
pub const DELETE_ENVIRONMENT: Spec = Spec {
    id: "io.magentos.environment.delete",
    title: "Delete environment",
    capability: capability::ENVIRONMENT_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};

/// Grants a capability to a user or an agent, at a scope, never beyond what
/// the granter holds.
pub const GRANT_ACCESS: Spec = Spec {
    id: "io.magentos.access.grant",
    title: "Grant capability",
    capability: capability::ACCESS_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Revokes a grant at once.
pub const REVOKE_GRANT: Spec = Spec {
    id: "io.magentos.access.revoke",
    title: "Revoke grant",
    capability: capability::ACCESS_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Approves, narrows, or denies an agent's request for a capability.
pub const ANSWER_REQUEST: Spec = Spec {
    id: "io.magentos.access.answer",
    title: "Answer request",
    capability: capability::ACCESS_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Lets agents ask for capabilities at a scope, or stops them.
pub const SET_DELEGATION: Spec = Spec {
    id: "io.magentos.access.delegation",
    title: "Switch agent requests",
    capability: capability::DELEGATION_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};

/// Sets a scope's kit settings: which kits are on, and the limits of the
/// sandboxes that run them. A scope can only narrow what the scopes above it
/// allow.
pub const SET_KIT_SETTINGS: Spec = Spec {
    id: "io.magentos.kit.settings",
    title: "Set kit settings",
    capability: capability::KIT_MANAGE,
    danger: Danger::Confirm,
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

/// Asks an agent to finish its task and claim no other.
pub const DRAIN_AGENT: Spec = Spec {
    id: "io.magentos.agent.drain",
    title: "Drain agent",
    capability: capability::AGENT_STOP,
    danger: Danger::Confirm,
    intervention: false,
};

/// Lets a drained agent claim tasks again.
pub const RESUME_AGENT: Spec = Spec {
    id: "io.magentos.agent.resume",
    title: "Resume agent",
    capability: capability::AGENT_STOP,
    danger: Danger::Safe,
    intervention: false,
};

/// Tells the agent working on a task something.
pub const SEND_MESSAGE: Spec = Spec {
    id: "io.magentos.task.message",
    title: "Send message",
    capability: capability::ATTEMPT_STEER,
    danger: Danger::Safe,
    intervention: true,
};

/// Pauses, resumes, gates, or edits the loop of an attempt in flight.
pub const CONTROL_ATTEMPT: Spec = Spec {
    id: "io.magentos.task.control",
    title: "Control attempt",
    capability: capability::ATTEMPT_STEER,
    danger: Danger::Safe,
    intervention: true,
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
/// Opens an issue in a tracker, for a task that mirrors it.
pub const OPEN_ISSUE: Spec = Spec {
    id: "io.magentos.issue.create",
    title: "Open issue",
    capability: capability::TASK_CREATE,
    danger: Danger::Safe,
    intervention: false,
};
/// Creates the work task a discussion's agent proposed, which closes the
/// discussion.
pub const ACCEPT_TICKET: Spec = Spec {
    id: "io.magentos.task.accept_ticket",
    title: "Create ticket",
    capability: capability::TASK_CREATE,
    danger: Danger::Safe,
    intervention: false,
};
/// Changes a task's title, description, or priority.
pub const EDIT_TASK: Spec = Spec {
    id: "io.magentos.task.update",
    title: "Edit task",
    capability: capability::TASK_CREATE,
    danger: Danger::Safe,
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

/// Creates an organisation, user, group, project, or repository.
pub const CREATE_RESOURCE: Spec = Spec {
    id: "io.magentos.catalog.create",
    title: "Create",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Renames an organisation, user, group, connection, project, or repository.
pub const RENAME_RESOURCE: Spec = Spec {
    id: "io.magentos.catalog.rename",
    title: "Rename",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Sets the longest lease an agent of a project may hold.
pub const EDIT_PROJECT: Spec = Spec {
    id: "io.magentos.project.update",
    title: "Edit project",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Changes a repository's remote, default ref, or integration policy.
pub const EDIT_REPOSITORY: Spec = Spec {
    id: "io.magentos.repository.update",
    title: "Edit repository",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Moves a group, project, or repository somewhere else in the catalog.
pub const MOVE_RESOURCE: Spec = Spec {
    id: "io.magentos.catalog.move",
    title: "Move",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes an organisation, user, group, connection, project, or
/// repository, and with `force` what it owns.
pub const DELETE_RESOURCE: Spec = Spec {
    id: "io.magentos.catalog.delete",
    title: "Delete",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};

/// Makes a person a direct member of a group.
pub const ADD_GROUP_MEMBER: Spec = Spec {
    id: "io.magentos.group.member.add",
    title: "Add to group",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Ends a person's direct membership of a group; their account stays.
pub const REMOVE_GROUP_MEMBER: Spec = Spec {
    id: "io.magentos.group.member.remove",
    title: "Remove from group",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Disables a person's account: they can no longer sign in, and nothing
/// enables it again.
pub const DISABLE_ACCOUNT: Spec = Spec {
    id: "io.magentos.account.disable",
    title: "Disable account",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Defines a custom role for the whole deployment.
pub const DEFINE_ROLE: Spec = Spec {
    id: "io.magentos.role.define",
    title: "Define role",
    capability: capability::ROLE_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Renames a custom role or changes what it allows, for every binding of it.
pub const EDIT_ROLE: Spec = Spec {
    id: "io.magentos.role.edit",
    title: "Edit role",
    capability: capability::ROLE_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes a custom role no binding gives.
pub const DELETE_ROLE: Spec = Spec {
    id: "io.magentos.role.delete",
    title: "Delete role",
    capability: capability::ROLE_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Gives a person or a group a role on an organization, a project, or an
/// agent of one's own.
pub const GIVE_ROLE: Spec = Spec {
    id: "io.magentos.role.give",
    title: "Give role",
    capability: capability::ROLE_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Takes back a role someone was given.
pub const TAKE_BACK_ROLE: Spec = Spec {
    id: "io.magentos.role.take_back",
    title: "Take back role",
    capability: capability::ROLE_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};

/// Approves an instruction as the operator read it: every task its nodes
/// hold receives it from then on.
pub const APPROVE_INSTRUCTION: Spec = Spec {
    id: "io.magentos.instruction.approve",
    title: "Approve instruction",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Deletes an instruction and its assignments.
pub const DELETE_INSTRUCTION: Spec = Spec {
    id: "io.magentos.instruction.delete",
    title: "Delete instruction",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Destructive,
    intervention: false,
};
/// Assigns an instruction to a node, or unlocks it at the organisation.
pub const ASSIGN_INSTRUCTION: Spec = Spec {
    id: "io.magentos.instruction.assign",
    title: "Assign instruction",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Safe,
    intervention: false,
};
/// Locks an instruction's name at the organisation: no lower block replaces it.
pub const LOCK_INSTRUCTION: Spec = Spec {
    id: "io.magentos.instruction.lock",
    title: "Lock instruction",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};
/// Takes an instruction off a node.
pub const UNASSIGN_INSTRUCTION: Spec = Spec {
    id: "io.magentos.instruction.unassign",
    title: "Unassign instruction",
    capability: capability::CATALOG_MANAGE,
    danger: Danger::Confirm,
    intervention: false,
};

/// Every kind of operation, for help screens and palettes.
pub const CATALOG: [&Spec; 66] = [
    &CREATE_TASK,
    &OPEN_ISSUE,
    &ACCEPT_TICKET,
    &EDIT_TASK,
    &ADD_DEPENDENCY,
    &REMOVE_DEPENDENCY,
    &RELEASE_TASK,
    &DELETE_TASK,
    &SET_TAG,
    &REMOVE_TAG,
    &SET_SECRET,
    &DELETE_SECRET,
    &SET_VARIABLE,
    &DELETE_VARIABLE,
    &PUT_ENVIRONMENT,
    &DELETE_ENVIRONMENT,
    &ROLLBACK_ENVIRONMENT,
    &SAVE_DOCUMENT,
    &ROLLBACK_DOCUMENT,
    &SET_DOCUMENT_STATUS,
    &ANSWER_DOCUMENT_PROPOSAL,
    &START_FLOW,
    &APPROVE_FLOW_STEP,
    &SPLIT_TASK,
    &ANSWER_SPLIT_PROPOSAL,
    &MATERIALIZE_FEATURE,
    &ANSWER_FEATURE_DECISION,
    &APPROVE_ENVIRONMENT_CHANGE,
    &REJECT_ENVIRONMENT_CHANGE,
    &TRUST_RUNNER_HOST,
    &CREATE_SYNC_LINK,
    &DELETE_SYNC_LINK,
    &RUN_SYNC_LINK,
    &DISABLE_AGENT,
    &DRAIN_AGENT,
    &RESUME_AGENT,
    &SEND_MESSAGE,
    &CONTROL_ATTEMPT,
    &APPROVE_CHANGE,
    &REJECT_CHANGE,
    &REQUEUE_TASK,
    &RETRY_DEAD_LETTER,
    &CREATE_RESOURCE,
    &RENAME_RESOURCE,
    &EDIT_PROJECT,
    &EDIT_REPOSITORY,
    &MOVE_RESOURCE,
    &DELETE_RESOURCE,
    &ADD_GROUP_MEMBER,
    &REMOVE_GROUP_MEMBER,
    &DISABLE_ACCOUNT,
    &GRANT_ACCESS,
    &REVOKE_GRANT,
    &ANSWER_REQUEST,
    &SET_DELEGATION,
    &SET_KIT_SETTINGS,
    &DEFINE_ROLE,
    &EDIT_ROLE,
    &DELETE_ROLE,
    &GIVE_ROLE,
    &TAKE_BACK_ROLE,
    &APPROVE_INSTRUCTION,
    &DELETE_INSTRUCTION,
    &ASSIGN_INSTRUCTION,
    &LOCK_INSTRUCTION,
    &UNASSIGN_INSTRUCTION,
];

/// One operation with its arguments, ready to run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    /// Release the lease of `task_id` whose epoch is `lease_epoch`. The epoch
    /// fences the release, so a stale view cannot release a newer holder.
    ReleaseTask {
        task_id: TaskId,
        lease_epoch: i64,
    },
    DeleteTask {
        task_id: TaskId,
    },
    /// Set `key` to `value` on a resource; an empty value sets a bare tag.
    SetTag {
        resource: ResourceKind,
        id: Uuid,
        key: String,
        value: String,
    },
    RemoveTag {
        resource: ResourceKind,
        id: Uuid,
        key: String,
    },
    /// Set a secret's value and exposure. The value shows in no output.
    SetSecret {
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
        value: SecretValue,
        exposure: SecretExposure,
    },
    /// Delete a secret and every version of its value.
    DeleteSecret {
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
    },
    /// Set a variable, a value that is not secret.
    SetVariable {
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
        request: SetVariableRequest,
    },
    /// Delete a variable.
    DeleteVariable {
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
    },
    /// Create an environment, or change what agents may do with it.
    PutEnvironment {
        scope: SecretScope,
        name: EnvironmentName,
        request: PutEnvironmentRequest,
    },
    /// Return an environment's settings and variables to a revision.
    RollbackEnvironment {
        scope: SecretScope,
        name: EnvironmentName,
        revision: i64,
    },
    /// Save a revision of a versioned document.
    SaveDocument {
        kind: DocumentKind,
        name: String,
        request: SaveDocumentRequest,
    },
    /// Restore a document to an earlier revision, as a new one.
    RollbackDocument {
        kind: DocumentKind,
        name: String,
        request: RollbackDocumentRequest,
    },
    /// Approve a document's revision, or send it back to draft.
    SetDocumentStatus {
        kind: DocumentKind,
        name: String,
        request: SetDocumentStatusRequest,
    },
    /// Accept or reject a revision an agent proposed.
    AnswerDocumentProposal {
        proposal_id: Uuid,
        accept: bool,
    },
    /// Start a flow on a task.
    StartFlow {
        task_id: TaskId,
        request: StartFlowRequest,
    },
    /// Approve the step a flow waits for.
    ApproveFlowStep {
        task_id: TaskId,
    },
    /// Split a task into subtasks within the limits.
    SplitTask {
        task_id: TaskId,
        request: SplitTaskRequest,
    },
    /// Accept or reject a split an agent proposed.
    AnswerSplitProposal {
        task_id: TaskId,
        proposal_id: Uuid,
        accept: bool,
    },
    /// Turn an approved feature brief into tasks.
    MaterializeFeature {
        request: MaterializeFeatureRequest,
    },
    /// Answer one decision of a feature brief.
    AnswerFeatureDecision {
        name: String,
        request: AnswerDecisionRequest,
    },
    /// Apply a change an agent proposed to an environment.
    ApproveEnvironmentChange {
        change_id: EnvironmentChangeId,
    },
    /// Decline a change an agent proposed to an environment.
    RejectEnvironmentChange {
        change_id: EnvironmentChangeId,
    },
    /// Link an environment to a repository of an external platform.
    CreateSyncLink {
        scope: SecretScope,
        request: CreateSyncLinkRequest,
    },
    /// Remove a sync link.
    DeleteSyncLink {
        scope: SecretScope,
        link_id: SyncLinkId,
    },
    /// Mirror an environment to or from its platform.
    RunSyncLink {
        scope: SecretScope,
        link_id: SyncLinkId,
    },
    /// Trust a runner host, or stop.
    TrustRunnerHost {
        host_id: RunnerHostId,
        trusted: bool,
    },
    /// Delete an environment with its variables and secrets.
    DeleteEnvironment {
        scope: SecretScope,
        name: EnvironmentName,
    },
    /// Grant a capability.
    GrantAccess {
        request: Box<GrantRequest>,
    },
    /// Revoke a grant.
    RevokeGrant {
        grant_id: Uuid,
    },
    /// Answer an agent's request for a capability.
    AnswerRequest {
        request_id: Uuid,
        answer: RequestAnswer,
    },
    /// Switch agent requests on or off at a scope.
    SetDelegation {
        setting: DelegationSetting,
    },
    /// Set a scope's kit settings.
    SetKitSettings {
        request: Box<SetKitSettingsRequest>,
    },
    /// Disable an agent and every token it holds.
    DisableAgent {
        agent_id: AgentId,
    },
    /// Drain an agent, or let it claim again.
    CommandAgent {
        agent_id: AgentId,
        command: AgentCommand,
    },
    /// Tell the agent working on an attempt something.
    SendMessage {
        task_id: TaskId,
        lease_epoch: i64,
        body: String,
    },
    /// Pause, resume, approve a gate of, or edit the loop of an attempt.
    ControlAttempt {
        task_id: TaskId,
        request: ControlRequest,
    },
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
    RetryDeadLetter {
        delivery_id: Uuid,
    },
    /// Make `task_id` wait until `depends_on` completes.
    AddDependency {
        task_id: TaskId,
        depends_on: TaskId,
    },
    /// Stop `task_id` waiting on `depends_on`.
    RemoveDependency {
        task_id: TaskId,
        depends_on: TaskId,
    },
    /// Create a task on `base_sha` of a repository, mirroring `issue` if any.
    CreateTask {
        repository_id: RepositoryId,
        title: String,
        /// What to do, in full; an issue's body when created from one.
        description: Option<String>,
        priority: Option<i32>,
        base_sha: String,
        issue: Option<IssueLink>,
    },
    /// Change what of a task's title, description, and priority is `Some`.
    EditTask {
        task_id: TaskId,
        title: Option<String>,
        description: Option<String>,
        priority: Option<i32>,
    },
    /// Create an organisation, user, group, project, or repository.
    Create(NewResource),
    /// Give a resource a new name.
    Rename {
        resource: ResourceKind,
        id: Uuid,
        name: String,
    },
    /// Set the longest lease an agent of the project may hold.
    EditProject {
        project_id: ProjectId,
        max_lease_seconds: u32,
    },
    /// Change what of a repository is `Some`.
    EditRepository {
        repository_id: RepositoryId,
        git_remote_url: Option<Url>,
        default_ref: Option<String>,
        required_approvals: Option<u32>,
        merge_method: Option<String>,
    },
    /// Move a group under `parent_group_id`, or to the top of its
    /// organisation.
    MoveGroup {
        group_id: GroupId,
        parent_group_id: Option<GroupId>,
    },
    /// Move a project to another owner; `force` detaches what the new owner
    /// may not use.
    MoveProject {
        project_id: ProjectId,
        owner: ProjectOwner,
        force: bool,
    },
    /// Move a repository to another project; `force` detaches what the new
    /// project may not use.
    MoveRepository {
        repository_id: RepositoryId,
        project_id: ProjectId,
        force: bool,
    },
    /// Delete a resource; `force` removes or detaches what it owns.
    Delete {
        resource: ResourceKind,
        id: Uuid,
        name: String,
        force: bool,
    },
    /// Make `user_id` a direct member of `group_id`.
    AddGroupMember {
        group_id: GroupId,
        user_id: UserId,
    },
    /// End the direct membership of `user_id` in `group_id`.
    RemoveGroupMember {
        group_id: GroupId,
        user_id: UserId,
    },
    /// Disable the account of `user_id`.
    DisableAccount {
        user_id: UserId,
    },
    /// Define a custom role.
    DefineRole(CreateRoleRequest),
    /// Change what of a custom role `request` names.
    EditRole {
        role_id: RoleId,
        request: UpdateRoleRequest,
    },
    /// Delete the custom role `role_id`, named `name`.
    DeleteRole {
        role_id: RoleId,
        name: String,
    },
    /// Give a role.
    GiveRole(CreateRoleBindingRequest),
    /// Take back the role binding `binding_id`.
    TakeBackRole {
        binding_id: RoleBindingId,
    },
    /// Approve an instruction whose body hashes to `content_hash`, as read.
    ApproveInstruction {
        instruction_id: Uuid,
        content_hash: String,
    },
    /// Delete an instruction and its assignments.
    DeleteInstruction {
        instruction_id: Uuid,
    },
    /// Assign an instruction to a node; `locked` at the organisation locks it.
    AssignInstruction {
        instruction_id: Uuid,
        assignment: InstructionAssignment,
    },
    /// Take an instruction off a node.
    UnassignInstruction {
        instruction_id: Uuid,
        scope: Scope,
        scope_id: Uuid,
    },
}

/// A resource to create, with what it needs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NewResource {
    Organization {
        name: String,
    },
    /// A person, invited by email to the identity service: `name` is their
    /// display name.
    User {
        email: String,
        name: String,
    },
    Group {
        organization_id: OrganizationId,
        parent_group_id: Option<GroupId>,
        name: String,
    },
    Project {
        owner: ProjectOwner,
        name: String,
    },
    Repository {
        project_id: ProjectId,
        name: String,
        git_remote_url: Url,
        default_ref: Option<String>,
    },
}

impl NewResource {
    /// What kind of resource it is.
    pub fn kind(&self) -> ResourceKind {
        match self {
            Self::Organization { .. } => ResourceKind::Organization,
            Self::User { .. } => ResourceKind::User,
            Self::Group { .. } => ResourceKind::Group,
            Self::Project { .. } => ResourceKind::Project,
            Self::Repository { .. } => ResourceKind::Repository,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Organization { name }
            | Self::User { name, .. }
            | Self::Group { name, .. }
            | Self::Project { name, .. }
            | Self::Repository { name, .. } => name,
        }
    }
}

/// The tracker issue a new task mirrors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IssueLink {
    /// Connection the tracker is read through.
    pub connection_id: ConnectionId,
    /// The issue's identifier in the tracker, such as `acme/app#42`.
    pub external_id: String,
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
            Self::SetSecret { .. } => &SET_SECRET,
            Self::DeleteSecret { .. } => &DELETE_SECRET,
            Self::SetVariable { .. } => &SET_VARIABLE,
            Self::DeleteVariable { .. } => &DELETE_VARIABLE,
            Self::PutEnvironment { .. } => &PUT_ENVIRONMENT,
            Self::DeleteEnvironment { .. } => &DELETE_ENVIRONMENT,
            Self::RollbackEnvironment { .. } => &ROLLBACK_ENVIRONMENT,
            Self::SaveDocument { .. } => &SAVE_DOCUMENT,
            Self::RollbackDocument { .. } => &ROLLBACK_DOCUMENT,
            Self::SetDocumentStatus { .. } => &SET_DOCUMENT_STATUS,
            Self::AnswerDocumentProposal { .. } => &ANSWER_DOCUMENT_PROPOSAL,
            Self::StartFlow { .. } => &START_FLOW,
            Self::ApproveFlowStep { .. } => &APPROVE_FLOW_STEP,
            Self::SplitTask { .. } => &SPLIT_TASK,
            Self::AnswerSplitProposal { .. } => &ANSWER_SPLIT_PROPOSAL,
            Self::MaterializeFeature { .. } => &MATERIALIZE_FEATURE,
            Self::AnswerFeatureDecision { .. } => &ANSWER_FEATURE_DECISION,
            Self::ApproveEnvironmentChange { .. } => &APPROVE_ENVIRONMENT_CHANGE,
            Self::RejectEnvironmentChange { .. } => &REJECT_ENVIRONMENT_CHANGE,
            Self::TrustRunnerHost { .. } => &TRUST_RUNNER_HOST,
            Self::CreateSyncLink { .. } => &CREATE_SYNC_LINK,
            Self::DeleteSyncLink { .. } => &DELETE_SYNC_LINK,
            Self::RunSyncLink { .. } => &RUN_SYNC_LINK,
            Self::GrantAccess { .. } => &GRANT_ACCESS,
            Self::RevokeGrant { .. } => &REVOKE_GRANT,
            Self::AnswerRequest { .. } => &ANSWER_REQUEST,
            Self::SetDelegation { .. } => &SET_DELEGATION,
            Self::SetKitSettings { .. } => &SET_KIT_SETTINGS,
            Self::DisableAgent { .. } => &DISABLE_AGENT,
            Self::SendMessage { .. } => &SEND_MESSAGE,
            Self::ControlAttempt { .. } => &CONTROL_ATTEMPT,
            Self::CommandAgent {
                command: AgentCommand::Drain,
                ..
            } => &DRAIN_AGENT,
            Self::CommandAgent { .. } => &RESUME_AGENT,
            Self::ApproveChange { .. } => &APPROVE_CHANGE,
            Self::RejectChange { .. } => &REJECT_CHANGE,
            Self::RequeueTask { .. } => &REQUEUE_TASK,
            Self::RetryDeadLetter { .. } => &RETRY_DEAD_LETTER,
            Self::CreateTask { .. } => &CREATE_TASK,
            Self::EditTask { .. } => &EDIT_TASK,
            Self::AddDependency { .. } => &ADD_DEPENDENCY,
            Self::RemoveDependency { .. } => &REMOVE_DEPENDENCY,
            Self::Create(_) => &CREATE_RESOURCE,
            Self::Rename { .. } => &RENAME_RESOURCE,
            Self::EditProject { .. } => &EDIT_PROJECT,
            Self::EditRepository { .. } => &EDIT_REPOSITORY,
            Self::MoveGroup { .. } | Self::MoveProject { .. } | Self::MoveRepository { .. } => {
                &MOVE_RESOURCE
            }
            Self::Delete { .. } => &DELETE_RESOURCE,
            Self::AddGroupMember { .. } => &ADD_GROUP_MEMBER,
            Self::RemoveGroupMember { .. } => &REMOVE_GROUP_MEMBER,
            Self::DisableAccount { .. } => &DISABLE_ACCOUNT,
            Self::DefineRole(_) => &DEFINE_ROLE,
            Self::EditRole { .. } => &EDIT_ROLE,
            Self::DeleteRole { .. } => &DELETE_ROLE,
            Self::GiveRole(_) => &GIVE_ROLE,
            Self::TakeBackRole { .. } => &TAKE_BACK_ROLE,
            Self::ApproveInstruction { .. } => &APPROVE_INSTRUCTION,
            Self::DeleteInstruction { .. } => &DELETE_INSTRUCTION,
            Self::AssignInstruction { assignment, .. } if assignment.locked => &LOCK_INSTRUCTION,
            Self::AssignInstruction { .. } => &ASSIGN_INSTRUCTION,
            Self::UnassignInstruction { .. } => &UNASSIGN_INSTRUCTION,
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
            Self::SendMessage {
                task_id,
                lease_epoch,
                ..
            } => Some(format!(
                "magentos tasks send --task-id {} --epoch {lease_epoch} --message '…'",
                task_id.0
            )),
            Self::ControlAttempt { task_id, request } => Some(format!(
                "magentos tasks control --task-id {} --epoch {} …",
                task_id.0, request.lease_epoch
            )),
            Self::CommandAgent { agent_id, command } => Some(format!(
                "magentos agents {} --agent-id {}",
                verb(*command),
                agent_id.0
            )),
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
                description,
                priority,
                base_sha,
                issue,
            } => {
                let mut command = format!(
                    "magentos tasks create --repository-id {} --title {} --base-sha {base_sha}",
                    repository_id.0,
                    quoted(title)
                );
                if let Some(description) = description {
                    command.push_str(&format!(" --description {}", quoted(description)));
                }
                if let Some(priority) = priority {
                    command.push_str(&format!(" --priority {priority}"));
                }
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
            Self::EditTask {
                task_id,
                title,
                description,
                priority,
            } => {
                let mut command = format!("magentos tasks update --task-id {}", task_id.0);
                if let Some(title) = title {
                    command.push_str(&format!(" --title {}", quoted(title)));
                }
                if let Some(description) = description {
                    command.push_str(&format!(" --description {}", quoted(description)));
                }
                if let Some(priority) = priority {
                    command.push_str(&format!(" --priority {priority}"));
                }
                Some(command)
            }
            Self::Create(resource) => Some(create_command(resource)),
            Self::Rename { resource, id, name } => Some(format!(
                "magentos rename {} {id} {}",
                resource.aggregate_type(),
                quoted(name)
            )),
            Self::EditProject {
                project_id,
                max_lease_seconds,
            } => Some(format!(
                "magentos projects update --project-id {} --max-lease-seconds {max_lease_seconds}",
                project_id.0
            )),
            Self::EditRepository {
                repository_id,
                git_remote_url,
                default_ref,
                required_approvals,
                merge_method,
            } => {
                let mut command = format!(
                    "magentos repositories update --repository-id {}",
                    repository_id.0
                );
                if let Some(url) = git_remote_url {
                    command.push_str(&format!(" --git-remote-url {}", quoted(url.as_str())));
                }
                if let Some(default_ref) = default_ref {
                    command.push_str(&format!(" --default-ref {}", quoted(default_ref)));
                }
                if let Some(approvals) = required_approvals {
                    command.push_str(&format!(" --required-approvals {approvals}"));
                }
                if let Some(method) = merge_method {
                    command.push_str(&format!(" --merge-method {method}"));
                }
                Some(command)
            }
            Self::MoveGroup {
                group_id,
                parent_group_id,
            } => Some(match parent_group_id {
                Some(parent) => format!(
                    "magentos move group {} --parent-group-id {}",
                    group_id.0, parent.0
                ),
                None => format!("magentos move group {} --top", group_id.0),
            }),
            Self::MoveProject {
                project_id,
                owner,
                force,
            } => {
                let owner = match owner {
                    ProjectOwner::Organization(id) => format!("--organization-id {}", id.0),
                    ProjectOwner::User(id) => format!("--user-id {}", id.0),
                };
                Some(format!(
                    "magentos move project {} {owner}{}",
                    project_id.0,
                    forced(*force)
                ))
            }
            Self::MoveRepository {
                repository_id,
                project_id,
                force,
            } => Some(format!(
                "magentos move repository {} --project-id {}{}",
                repository_id.0,
                project_id.0,
                forced(*force)
            )),
            Self::Delete {
                resource,
                id,
                force,
                ..
            } => Some(format!(
                "magentos delete {} {id}{}",
                resource.aggregate_type(),
                forced(*force)
            )),
            Self::AddGroupMember { group_id, user_id }
            | Self::RemoveGroupMember { group_id, user_id } => {
                let verb = if matches!(self, Self::AddGroupMember { .. }) {
                    "add-member"
                } else {
                    "remove-member"
                };
                Some(format!(
                    "magentos groups {verb} --group-id {} --user-id {}",
                    group_id.0, user_id.0
                ))
            }
            Self::DisableAccount { user_id } => {
                Some(format!("magentos users disable --user-id {}", user_id.0))
            }
            Self::DefineRole(request) => {
                let mut command = format!("magentos roles define --name {}", quoted(&request.name));
                if !request.description.is_empty() {
                    command.push_str(&format!(" --description {}", quoted(&request.description)));
                }
                for permission in &request.permissions {
                    command.push_str(&format!(" --permission {permission}"));
                }
                Some(command)
            }
            Self::EditRole { role_id, request } => {
                let mut command = format!("magentos roles edit --role-id {}", role_id.0);
                if let Some(name) = &request.name {
                    command.push_str(&format!(" --name {}", quoted(name)));
                }
                if let Some(description) = &request.description {
                    command.push_str(&format!(" --description {}", quoted(description)));
                }
                for permission in request.permissions.iter().flatten() {
                    command.push_str(&format!(" --permission {permission}"));
                }
                Some(command)
            }
            Self::DeleteRole { role_id, .. } => {
                Some(format!("magentos roles delete --role-id {}", role_id.0))
            }
            Self::GiveRole(request) => {
                let mut command = format!("magentos roles give --role {}", role_name(request.role));
                let flags = [
                    ("user-id", request.user_id.map(|id| id.0)),
                    ("group-id", request.group_id.map(|id| id.0)),
                    ("organization-id", request.organization_id.map(|id| id.0)),
                    ("project-id", request.project_id.map(|id| id.0)),
                    ("agent-id", request.agent_id.map(|id| id.0)),
                ];
                for (flag, id) in flags {
                    if let Some(id) = id {
                        command.push_str(&format!(" --{flag} {id}"));
                    }
                }
                Some(command)
            }
            Self::TakeBackRole { binding_id } => Some(format!(
                "magentos roles take-back --binding-id {}",
                binding_id.0
            )),
            // The CLI reads the hash it approves; it approves what it reads now.
            Self::ApproveInstruction { instruction_id, .. } => Some(format!(
                "magentos instructions approve --instruction-id {instruction_id}"
            )),
            Self::DeleteInstruction { instruction_id } => Some(format!(
                "magentos instructions delete --instruction-id {instruction_id}"
            )),
            Self::AssignInstruction {
                instruction_id,
                assignment,
            } => Some(format!(
                "magentos instructions assign --instruction-id {instruction_id} --scope {} --id {}{}",
                assignment.scope.as_str(),
                assignment.scope_id,
                if assignment.locked { " --lock" } else { "" }
            )),
            Self::UnassignInstruction {
                instruction_id,
                scope,
                scope_id,
            } => Some(format!(
                "magentos instructions unassign --instruction-id {instruction_id} --scope {} --id {scope_id}",
                scope.as_str()
            )),
            Self::DeleteSecret {
                scope,
                environment,
                name,
            } => Some(format!(
                "magentos secrets delete {name} --{} {}{}",
                scope.resource().aggregate_type(),
                scope.id(),
                environment
                    .as_ref()
                    .map(|environment| format!(" --environment {environment}"))
                    .unwrap_or_default()
            )),
            // The value would show in the command: it is read from a file.
            Self::DeleteTask { .. }
            | Self::SetTag { .. }
            | Self::RemoveTag { .. }
            | Self::GrantAccess { .. }
            | Self::RevokeGrant { .. }
            | Self::AnswerRequest { .. }
            | Self::SetDelegation { .. }
            | Self::SetKitSettings { .. }
            | Self::SetSecret { .. }
            | Self::SetVariable { .. }
            | Self::DeleteVariable { .. }
            | Self::PutEnvironment { .. }
            | Self::RollbackEnvironment { .. }
            | Self::SaveDocument { .. }
            | Self::RollbackDocument { .. }
            | Self::SetDocumentStatus { .. }
            | Self::AnswerDocumentProposal { .. }
            | Self::StartFlow { .. }
            | Self::ApproveFlowStep { .. }
            | Self::SplitTask { .. }
            | Self::AnswerSplitProposal { .. }
            | Self::MaterializeFeature { .. }
            | Self::AnswerFeatureDecision { .. }
            | Self::ApproveEnvironmentChange { .. }
            | Self::RejectEnvironmentChange { .. }
            | Self::TrustRunnerHost { .. }
            | Self::CreateSyncLink { .. }
            | Self::DeleteSyncLink { .. }
            | Self::RunSyncLink { .. }
            | Self::DeleteEnvironment { .. } => None,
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
            Self::SetSecret {
                scope,
                environment,
                name,
                value,
                exposure,
            } => {
                let request = SetSecretRequest {
                    value: value.0.clone(),
                    exposure: *exposure,
                };
                json(
                    api.set_secret(*scope, environment.as_ref(), name, &request, key)
                        .await,
                )
            }
            Self::DeleteSecret {
                scope,
                environment,
                name,
            } => json(
                api.delete_secret(*scope, environment.as_ref(), name, key)
                    .await,
            ),
            Self::SetVariable {
                scope,
                environment,
                name,
                request,
            } => json(
                api.set_variable(*scope, environment.as_ref(), name, request, key)
                    .await,
            ),
            Self::DeleteVariable {
                scope,
                environment,
                name,
            } => json(
                api.delete_variable(*scope, environment.as_ref(), name, key)
                    .await,
            ),
            Self::PutEnvironment {
                scope,
                name,
                request,
            } => json(api.put_environment(*scope, name, request, key).await),
            Self::RollbackEnvironment {
                scope,
                name,
                revision,
            } => json(api.rollback_environment(*scope, name, *revision, key).await),
            Self::SaveDocument {
                kind,
                name,
                request,
            } => json(api.save_document(*kind, name, request, key).await),
            Self::RollbackDocument {
                kind,
                name,
                request,
            } => json(api.rollback_document(*kind, name, request, key).await),
            Self::SetDocumentStatus {
                kind,
                name,
                request,
            } => json(api.set_document_status(*kind, name, request, key).await),
            Self::AnswerDocumentProposal {
                proposal_id,
                accept,
            } => json(
                api.answer_document_proposal(
                    *proposal_id,
                    &AnswerProposalRequest { accept: *accept },
                    key,
                )
                .await,
            ),
            Self::StartFlow { task_id, request } => {
                json(api.start_flow(*task_id, request, key).await)
            }
            Self::ApproveFlowStep { task_id } => json(api.approve_flow_step(*task_id, key).await),
            Self::SplitTask { task_id, request } => {
                json(api.split_task(*task_id, request, key).await)
            }
            Self::AnswerSplitProposal {
                task_id,
                proposal_id,
                accept,
            } => json(
                api.answer_split_proposal(*task_id, *proposal_id, *accept, key)
                    .await,
            ),
            Self::MaterializeFeature { request } => {
                json(api.materialize_feature(request, key).await)
            }
            Self::AnswerFeatureDecision { name, request } => {
                json(api.answer_feature_decision(name, request, key).await)
            }
            Self::ApproveEnvironmentChange { change_id } => {
                json(api.decide_environment_change(*change_id, true, key).await)
            }
            Self::RejectEnvironmentChange { change_id } => {
                json(api.decide_environment_change(*change_id, false, key).await)
            }
            Self::TrustRunnerHost { host_id, trusted } => {
                json(api.trust_runner_host(*host_id, *trusted, key).await)
            }
            Self::CreateSyncLink { scope, request } => {
                json(api.create_sync_link(*scope, request, key).await)
            }
            Self::DeleteSyncLink { scope, link_id } => {
                json(api.delete_sync_link(*scope, *link_id, key).await)
            }
            Self::RunSyncLink { scope, link_id } => {
                json(api.run_sync_link(*scope, *link_id, key).await)
            }
            Self::DeleteEnvironment { scope, name } => {
                json(api.delete_environment(*scope, name, key).await)
            }
            Self::GrantAccess { request } => json(api.grant_access(request.as_ref(), key).await),
            Self::RevokeGrant { grant_id } => json(api.revoke_grant(*grant_id, key).await),
            Self::AnswerRequest { request_id, answer } => {
                json(api.answer_request(*request_id, answer, key).await)
            }
            Self::SetDelegation { setting } => json(api.set_delegation(setting, key).await),
            Self::SetKitSettings { request } => {
                json(api.set_kit_settings(request.as_ref(), key).await)
            }
            Self::DisableAgent { agent_id } => json(api.disable_agent(*agent_id, key).await),
            Self::SendMessage {
                task_id,
                lease_epoch,
                body,
            } => {
                let request = SendMessageRequest {
                    lease_epoch: *lease_epoch,
                    body: body.clone(),
                };
                json(api.send_message(*task_id, &request, key).await)
            }
            Self::ControlAttempt { task_id, request } => {
                json(api.control_attempt(*task_id, request, key).await)
            }
            Self::CommandAgent { agent_id, command } => {
                let request = AgentCommandRequest { command: *command };
                json(api.command_agent(*agent_id, &request, key).await)
            }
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
                description,
                priority,
                base_sha,
                issue,
            } => {
                let request = CreateTaskRequest {
                    parent_task_id: None,
                    kind: None,
                    repository_id: *repository_id,
                    title: title.clone(),
                    base_sha: base_sha.clone(),
                    description: description.clone(),
                    priority: *priority,
                    external_link: issue.as_ref().map(|issue| TaskExternalLinkRequest {
                        connection_id: issue.connection_id,
                        external_id: issue.external_id.clone(),
                        url: issue.url.clone(),
                    }),
                    assigned_agent_id: None,
                    environment: None,
                };
                json(api.create_task(&request, key).await)
            }
            Self::EditTask {
                task_id,
                title,
                description,
                priority,
            } => {
                let request = UpdateTaskRequest {
                    title: title.clone(),
                    description: description.clone(),
                    priority: *priority,
                };
                json(api.update_task(*task_id, &request, key).await)
            }
            Self::Create(resource) => create(api, resource, key).await,
            Self::Rename { resource, id, name } => api.rename(*resource, *id, name, key).await,
            Self::EditProject {
                project_id,
                max_lease_seconds,
            } => {
                let request = UpdateProjectRequest {
                    name: None,
                    max_lease_seconds: Some(*max_lease_seconds),
                };
                json(api.update_project(*project_id, &request, key).await)
            }
            Self::EditRepository {
                repository_id,
                git_remote_url,
                default_ref,
                required_approvals,
                merge_method,
            } => {
                let request = UpdateRepositoryRequest {
                    git_remote_url: git_remote_url.clone(),
                    default_ref: default_ref.clone(),
                    required_approvals: *required_approvals,
                    merge_method: merge_method.clone(),
                    ..UpdateRepositoryRequest::default()
                };
                json(api.update_repository(*repository_id, &request, key).await)
            }
            Self::MoveGroup {
                group_id,
                parent_group_id,
            } => {
                let request = MoveGroupRequest {
                    parent_group_id: *parent_group_id,
                };
                json(api.move_group(*group_id, &request, key).await)
            }
            Self::MoveProject {
                project_id,
                owner,
                force,
            } => {
                let request = MoveProjectRequest {
                    owner: owner.clone(),
                    force: *force,
                };
                json(api.move_project(*project_id, &request, key).await)
            }
            Self::MoveRepository {
                repository_id,
                project_id,
                force,
            } => {
                let request = MoveRepositoryRequest {
                    project_id: *project_id,
                    force: *force,
                };
                json(api.move_repository(*repository_id, &request, key).await)
            }
            Self::Delete {
                resource,
                id,
                force,
                ..
            } => json(api.delete(*resource, *id, *force, key).await),
            Self::AddGroupMember { group_id, user_id } => {
                json(api.add_group_member(*group_id, *user_id, key).await)
            }
            Self::RemoveGroupMember { group_id, user_id } => {
                json(api.remove_group_member(*group_id, *user_id, key).await)
            }
            Self::DisableAccount { user_id } => json(api.disable_account(*user_id, key).await),
            Self::DefineRole(request) => json(api.create_role(request, key).await),
            Self::EditRole { role_id, request } => {
                json(api.update_role(*role_id, request, key).await)
            }
            Self::DeleteRole { role_id, .. } => json(api.delete_role(*role_id, key).await),
            Self::GiveRole(request) => json(api.create_role_binding(request, key).await),
            Self::TakeBackRole { binding_id } => {
                json(api.delete_role_binding(*binding_id, key).await)
            }
            Self::ApproveInstruction {
                instruction_id,
                content_hash,
            } => json(
                api.approve_instruction(*instruction_id, content_hash, key)
                    .await,
            ),
            Self::DeleteInstruction { instruction_id } => {
                json(api.delete_instruction(*instruction_id, key).await)
            }
            Self::AssignInstruction {
                instruction_id,
                assignment,
            } => json(
                api.assign_instruction(*instruction_id, assignment, key)
                    .await,
            ),
            Self::UnassignInstruction {
                instruction_id,
                scope,
                scope_id,
            } => json(
                api.unassign_instruction(*instruction_id, *scope, *scope_id, key)
                    .await,
            ),
        }
    }
}

async fn create(api: &ApiClient, resource: &NewResource, key: &str) -> Result<Value, ApiError> {
    match resource.clone() {
        NewResource::Organization { name } => json(
            api.create_organization(&CreateOrganizationRequest { name }, key)
                .await,
        ),
        NewResource::User { email, name } => json(
            api.create_account(
                &CreateAccountRequest {
                    email,
                    display_name: name,
                },
                key,
            )
            .await,
        ),
        NewResource::Group {
            organization_id,
            parent_group_id,
            name,
        } => {
            let request = CreateGroupRequest {
                organization_id,
                parent_group_id,
                name,
            };
            json(api.create_group(&request, key).await)
        }
        NewResource::Project { owner, name } => json(
            api.create_project(&CreateProjectRequest { name, owner }, key)
                .await,
        ),
        NewResource::Repository {
            project_id,
            name,
            git_remote_url,
            default_ref,
        } => {
            let request = CreateRepositoryRequest {
                project_id,
                name,
                git_remote_url,
                default_ref,
                connection_id: None,
            };
            json(api.create_repository(&request, key).await)
        }
    }
}

fn create_command(resource: &NewResource) -> String {
    match resource {
        NewResource::Organization { name } => {
            format!("magentos organizations create --name {}", quoted(name))
        }
        NewResource::User { email, name } => format!(
            "magentos users create --email {} --name {}",
            quoted(email),
            quoted(name)
        ),
        NewResource::Group {
            organization_id,
            parent_group_id,
            name,
        } => {
            let parent = parent_group_id
                .map(|parent| format!(" --parent-group-id {}", parent.0))
                .unwrap_or_default();
            format!(
                "magentos groups create --organization-id {}{parent} --name {}",
                organization_id.0,
                quoted(name)
            )
        }
        NewResource::Project { owner, name } => {
            let (kind, id) = match owner {
                ProjectOwner::Organization(id) => ("organization", id.0),
                ProjectOwner::User(id) => ("user", id.0),
            };
            format!(
                "magentos projects create --name {} --owner-type {kind} --owner-id {id}",
                quoted(name)
            )
        }
        NewResource::Repository {
            project_id,
            name,
            git_remote_url,
            default_ref,
        } => {
            let default_ref = default_ref
                .as_deref()
                .map(|default_ref| format!(" --default-ref {}", quoted(default_ref)))
                .unwrap_or_default();
            format!(
                "magentos repositories create --project-id {} --name {} --git-remote-url {}{default_ref}",
                project_id.0,
                quoted(name),
                quoted(git_remote_url.as_str())
            )
        }
    }
}

fn forced(force: bool) -> &'static str {
    if force { " --force" } else { "" }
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
            Self::SetSecret {
                scope,
                environment,
                name,
                exposure,
                ..
            } => write!(
                formatter,
                "set secret {name} of {} {}{} for the {}",
                scope.resource().aggregate_type(),
                scope.id(),
                in_environment(environment.as_ref()),
                exposure.as_str()
            ),
            Self::DeleteSecret {
                scope,
                environment,
                name,
            } => write!(
                formatter,
                "delete secret {name} of {} {}{}",
                scope.resource().aggregate_type(),
                scope.id(),
                in_environment(environment.as_ref())
            ),
            Self::SetVariable {
                scope,
                environment,
                name,
                ..
            } => write!(
                formatter,
                "set variable {name} of {} {}{}",
                scope.resource().aggregate_type(),
                scope.id(),
                in_environment(environment.as_ref())
            ),
            Self::DeleteVariable {
                scope,
                environment,
                name,
            } => write!(
                formatter,
                "delete variable {name} of {} {}{}",
                scope.resource().aggregate_type(),
                scope.id(),
                in_environment(environment.as_ref())
            ),
            Self::PutEnvironment { scope, name, .. } => write!(
                formatter,
                "save environment {name} of {} {}",
                scope.resource().aggregate_type(),
                scope.id()
            ),
            Self::RollbackEnvironment {
                scope,
                name,
                revision,
            } => write!(
                formatter,
                "roll environment {name} of {} {} back to revision {revision}",
                scope.resource().aggregate_type(),
                scope.id()
            ),
            Self::SaveDocument { kind, name, .. } => {
                write!(formatter, "save {} document {name}", kind.as_str())
            }
            Self::RollbackDocument {
                kind,
                name,
                request,
            } => write!(
                formatter,
                "roll {} document {name} back to revision {}",
                kind.as_str(),
                request.revision
            ),
            Self::SetDocumentStatus {
                kind,
                name,
                request,
            } => write!(
                formatter,
                "set {} document {name} to {}",
                kind.as_str(),
                request.status.as_str()
            ),
            Self::AnswerDocumentProposal {
                proposal_id,
                accept,
            } => write!(
                formatter,
                "{} document proposal {proposal_id}",
                if *accept { "accept" } else { "reject" }
            ),
            Self::StartFlow { task_id, request } => {
                write!(
                    formatter,
                    "start flow {} on task {}",
                    request.flow, task_id.0
                )
            }
            Self::ApproveFlowStep { task_id } => {
                write!(formatter, "approve the flow step of task {}", task_id.0)
            }
            Self::SplitTask { task_id, request } => write!(
                formatter,
                "split task {} into {} subtasks",
                task_id.0,
                request.subtasks.len()
            ),
            Self::AnswerSplitProposal {
                task_id, accept, ..
            } => write!(
                formatter,
                "{} the split proposed for task {}",
                if *accept { "accept" } else { "reject" },
                task_id.0
            ),
            Self::MaterializeFeature { request } => {
                write!(formatter, "materialize feature {}", request.name)
            }
            Self::AnswerFeatureDecision { name, request } => write!(
                formatter,
                "answer decision {} of feature {name}",
                request.decision_id
            ),
            Self::ApproveEnvironmentChange { change_id } => {
                write!(formatter, "approve environment change {}", change_id.0)
            }
            Self::RejectEnvironmentChange { change_id } => {
                write!(formatter, "reject environment change {}", change_id.0)
            }
            Self::CreateSyncLink { scope, request } => write!(
                formatter,
                "link {} of {} {} to {}",
                request
                    .environment
                    .as_ref()
                    .map_or("the base layer", |name| name.as_str()),
                scope.resource().aggregate_type(),
                scope.id(),
                request.repository
            ),
            Self::DeleteSyncLink { scope, link_id } => write!(
                formatter,
                "delete sync link {} of {} {}",
                link_id.0,
                scope.resource().aggregate_type(),
                scope.id()
            ),
            Self::RunSyncLink { scope, link_id } => write!(
                formatter,
                "run sync link {} of {} {}",
                link_id.0,
                scope.resource().aggregate_type(),
                scope.id()
            ),
            Self::TrustRunnerHost { host_id, trusted } => write!(
                formatter,
                "{} runner host {}",
                if *trusted { "trust" } else { "stop trusting" },
                host_id.0
            ),
            Self::DeleteEnvironment { scope, name } => write!(
                formatter,
                "delete environment {name} of {} {} with its variables and secrets",
                scope.resource().aggregate_type(),
                scope.id()
            ),
            Self::GrantAccess { request } => write!(
                formatter,
                "grant {} to {} {} at the {} scope",
                request.capability,
                request.subject.kind(),
                request.subject.uuid(),
                request.scope.scope
            ),
            Self::RevokeGrant { grant_id } => write!(formatter, "revoke grant {grant_id}"),
            Self::AnswerRequest { request_id, answer } => write!(
                formatter,
                "{} request {request_id}",
                match answer {
                    RequestAnswer::Approve { .. } => "approve",
                    RequestAnswer::Narrow { .. } => "approve, narrowed,",
                    RequestAnswer::Deny => "deny",
                }
            ),
            Self::SetDelegation { setting } => write!(
                formatter,
                "turn agent requests {} at the {} scope",
                if setting.enabled { "on" } else { "off" },
                setting.scope.scope
            ),
            Self::SetKitSettings { request } => write!(
                formatter,
                "set the kit settings of the {} scope",
                request.scope.scope
            ),
            Self::RemoveTag { resource, id, key } => write!(
                formatter,
                "remove tag {key} from {} {id}",
                resource.aggregate_type()
            ),
            Self::DisableAgent { agent_id } => {
                write!(formatter, "disable agent {} and its tokens", agent_id.0)
            }
            Self::SendMessage { task_id, .. } => {
                write!(formatter, "message the agent on task {}", task_id.0)
            }
            Self::ControlAttempt { task_id, .. } => {
                write!(formatter, "control the attempt on task {}", task_id.0)
            }
            Self::CommandAgent { agent_id, command } => {
                write!(formatter, "{} agent {}", verb(*command), agent_id.0)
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
            Self::EditTask { task_id, .. } => write!(formatter, "edit task {}", task_id.0),
            Self::Create(resource) => write!(
                formatter,
                "create {} {:?}",
                resource.kind().aggregate_type(),
                resource.name()
            ),
            Self::Rename { resource, id, name } => write!(
                formatter,
                "rename {} {id} to {name:?}",
                resource.aggregate_type()
            ),
            Self::EditProject {
                project_id,
                max_lease_seconds,
            } => write!(
                formatter,
                "cap leases of project {} at {max_lease_seconds}s",
                project_id.0
            ),
            Self::EditRepository { repository_id, .. } => {
                write!(formatter, "edit repository {}", repository_id.0)
            }
            Self::MoveGroup {
                group_id,
                parent_group_id: Some(parent),
            } => write!(
                formatter,
                "move group {} under group {}",
                group_id.0, parent.0
            ),
            Self::MoveGroup {
                group_id,
                parent_group_id: None,
            } => write!(
                formatter,
                "move group {} to the top of its organisation",
                group_id.0
            ),
            Self::MoveProject {
                project_id, owner, ..
            } => {
                let (kind, id) = match owner {
                    ProjectOwner::Organization(id) => ("organisation", id.0),
                    ProjectOwner::User(id) => ("user", id.0),
                };
                write!(formatter, "move project {} to {kind} {id}", project_id.0)
            }
            Self::MoveRepository {
                repository_id,
                project_id,
                ..
            } => write!(
                formatter,
                "move repository {} to project {}",
                repository_id.0, project_id.0
            ),
            Self::Delete {
                resource,
                name,
                force,
                ..
            } => write!(
                formatter,
                "delete {} {name:?}{}",
                resource.aggregate_type(),
                if *force { " and what it owns" } else { "" }
            ),
            Self::AddGroupMember { group_id, user_id } => {
                write!(formatter, "add user {} to group {}", user_id.0, group_id.0)
            }
            Self::RemoveGroupMember { group_id, user_id } => write!(
                formatter,
                "remove user {} from group {}",
                user_id.0, group_id.0
            ),
            Self::DisableAccount { user_id } => write!(
                formatter,
                "disable the account of user {}; they can no longer sign in",
                user_id.0
            ),
            Self::DefineRole(request) => write!(
                formatter,
                "define role {:?} with {} permission(s)",
                request.name,
                request.permissions.len()
            ),
            Self::EditRole { role_id, .. } => write!(
                formatter,
                "change role {}; every binding of it changes too",
                role_id.0
            ),
            Self::DeleteRole { name, .. } => write!(formatter, "delete role {name:?}"),
            Self::GiveRole(request) => {
                let subject = match (request.user_id, request.group_id) {
                    (Some(user), _) => format!("user {}", user.0),
                    (None, Some(group)) => format!("group {}", group.0),
                    (None, None) => "no one".to_owned(),
                };
                let scope = match (
                    request.organization_id,
                    request.project_id,
                    request.agent_id,
                ) {
                    (Some(organization), _, _) => format!("organization {}", organization.0),
                    (None, Some(project), _) => format!("project {}", project.0),
                    (None, None, Some(agent)) => format!("agent {}", agent.0),
                    (None, None, None) => "nothing".to_owned(),
                };
                write!(
                    formatter,
                    "give {subject} the role {} on {scope}",
                    role_name(request.role)
                )
            }
            Self::TakeBackRole { binding_id } => {
                write!(formatter, "take back role binding {}", binding_id.0)
            }
            Self::ApproveInstruction { instruction_id, .. } => {
                write!(formatter, "approve instruction {instruction_id}")
            }
            Self::DeleteInstruction { instruction_id } => {
                write!(formatter, "delete instruction {instruction_id}")
            }
            Self::AssignInstruction {
                instruction_id,
                assignment,
            } => write!(
                formatter,
                "{} instruction {instruction_id} at {} {}",
                if assignment.locked { "lock" } else { "assign" },
                assignment.scope.as_str(),
                assignment.scope_id
            ),
            Self::UnassignInstruction {
                instruction_id,
                scope,
                scope_id,
            } => write!(
                formatter,
                "take instruction {instruction_id} off {} {scope_id}",
                scope.as_str()
            ),
        }
    }
}

/// How a description names the environment a secret is in, with its leading
/// space, or nothing for a scope's base layer.
fn in_environment(environment: Option<&EnvironmentName>) -> String {
    environment
        .map(|environment| format!(" in environment {environment}"))
        .unwrap_or_default()
}

/// A secret's value, which `Debug` never shows.
#[derive(Clone, Eq, PartialEq)]
pub struct SecretValue(String);

impl SecretValue {
    /// Wraps a value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

/// `text` in single quotes, safe to paste into a POSIX shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl Danger {
    /// Name of the level in the exported catalog.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Confirm => "confirm",
            Self::Destructive => "destructive",
        }
    }
}

/// The catalog as a TypeScript module, for front ends that cannot link this
/// crate, such as the web console. Its tests write it to `web/src/gen/ops.ts`.
pub fn catalog_typescript() -> String {
    let mut out = String::from(
        "// Generated from magentos_ops::CATALOG by `cargo test -p magentos-ops`. Do not edit.\n\n\
         export type Danger = \"safe\" | \"confirm\" | \"destructive\";\n\n\
         export type OperationSpec = {\n  id: string;\n  title: string;\n  capability: string;\n  danger: Danger;\n  /** Whether the operator steps in where agents and the worker should have got on alone. */\n  intervention: boolean;\n};\n\n",
    );
    // `io.magentos.task.release` becomes `TASK_RELEASE`.
    let constant = |spec: &Spec| {
        spec.id
            .trim_start_matches("io.magentos.")
            .replace('.', "_")
            .to_ascii_uppercase()
    };
    for spec in CATALOG {
        out.push_str(&format!(
            "export const {}: OperationSpec = {{\n  id: \"{}\",\n  title: \"{}\",\n  capability: \"{}\",\n  danger: \"{}\",\n  intervention: {},\n}};\n\n",
            constant(spec),
            spec.id,
            spec.title,
            spec.capability,
            spec.danger.as_str(),
            spec.intervention,
        ));
    }
    let names: Vec<String> = CATALOG.iter().map(|spec| constant(spec)).collect();
    out.push_str(&format!(
        "export const CATALOG: readonly OperationSpec[] = [{}];\n",
        names.join(", ")
    ));
    out
}

/// How the CLI names `role`: a predefined role's name, or a custom role's
/// identifier.
fn role_name(role: RoleRef) -> String {
    match role {
        RoleRef::Predefined(role) => role.as_str().to_owned(),
        RoleRef::Custom(id) => id.0.to_string(),
    }
}

fn json<T: serde::Serialize>(result: Result<T, ApiError>) -> Result<Value, ApiError> {
    result.map(|value| serde_json::to_value(value).expect("API answers always serialize"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{CATALOG, Danger, Operation};
    use magentos_contracts::{
        ChangeId, ConnectionId, GroupId, ProjectId, ProjectOwner, RepositoryId, ResourceKind,
        TaskId, UserId, capability,
    };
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
    fn locking_an_instruction_is_its_own_operation_and_names_its_command() {
        let id = Uuid::nil();
        use magentos_contracts::{InstructionAssignment, Scope};
        let assign = |locked| Operation::AssignInstruction {
            instruction_id: id,
            assignment: InstructionAssignment {
                scope: Scope::Organization,
                scope_id: id,
                locked,
            },
        };
        assert_eq!(assign(true).spec().id, "io.magentos.instruction.lock");
        assert_eq!(assign(true).spec().danger, Danger::Confirm);
        assert_eq!(assign(false).spec().id, "io.magentos.instruction.assign");
        assert_eq!(
            assign(true).command().unwrap(),
            format!(
                "magentos instructions assign --instruction-id {id} --scope organization --id {id} --lock"
            )
        );
        let delete = Operation::DeleteInstruction { instruction_id: id };
        assert_eq!(delete.spec().danger, Danger::Destructive);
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

    /// Writes the catalog for the web console, which cannot link this crate.
    /// CI fails when the committed file differs from what this test writes.
    #[test]
    fn export_catalog_for_the_web_console() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/src/gen/ops.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, super::catalog_typescript()).unwrap();
    }

    #[test]
    fn the_exported_catalog_names_every_operation() {
        let typescript = super::catalog_typescript();

        for spec in CATALOG {
            assert!(
                typescript.contains(&format!("id: \"{}\"", spec.id)),
                "{}",
                spec.id
            );
        }
        assert!(typescript.contains("danger: \"destructive\""));
    }

    #[test]
    fn the_exported_catalog_says_which_operations_are_interventions() {
        let typescript = super::catalog_typescript();
        let entry = |spec: &super::Spec| {
            let start = typescript.find(&format!("id: \"{}\"", spec.id)).unwrap();
            let end = typescript[start..]
                .find("};")
                .expect("each entry ends with `};`");
            typescript[start..start + end].to_owned()
        };

        assert!(entry(&super::APPROVE_CHANGE).contains("intervention: true"));
        assert!(entry(&super::DELETE_TASK).contains("intervention: false"));
    }

    #[test]
    fn catalog_operations_name_the_cli_commands_that_make_them() {
        let id = Uuid::nil();
        let rename = Operation::Rename {
            resource: ResourceKind::Organization,
            id,
            name: "acme's".to_owned(),
        };
        let move_project = Operation::MoveProject {
            project_id: ProjectId(id),
            owner: ProjectOwner::User(UserId(id)),
            force: true,
        };
        let delete = Operation::Delete {
            resource: ResourceKind::Repository,
            id,
            name: "web".to_owned(),
            force: false,
        };

        assert_eq!(
            rename.command().as_deref(),
            Some("magentos rename organization 00000000-0000-0000-0000-000000000000 'acme'\\''s'")
        );
        assert_eq!(
            move_project.command().as_deref(),
            Some(
                "magentos move project 00000000-0000-0000-0000-000000000000 \
                 --user-id 00000000-0000-0000-0000-000000000000 --force"
            )
        );
        assert_eq!(delete.spec().danger, Danger::Destructive);
        assert_eq!(delete.to_string(), "delete repository \"web\"");
        for operation in [rename, move_project, delete] {
            assert_eq!(operation.spec().capability, capability::CATALOG_MANAGE);
        }
    }

    #[test]
    fn membership_and_account_operations_name_their_cli_commands() {
        let group_id = GroupId(Uuid::nil());
        let user_id = UserId(Uuid::nil());
        let add = Operation::AddGroupMember { group_id, user_id };
        let remove = Operation::RemoveGroupMember { group_id, user_id };
        let disable = Operation::DisableAccount { user_id };

        assert_eq!(
            add.command().as_deref(),
            Some(
                "magentos groups add-member --group-id 00000000-0000-0000-0000-000000000000 \
                 --user-id 00000000-0000-0000-0000-000000000000"
            )
        );
        assert!(
            remove
                .command()
                .is_some_and(|command| command.starts_with("magentos groups remove-member "))
        );
        assert_eq!(
            disable.command().as_deref(),
            Some("magentos users disable --user-id 00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(add.spec().danger, Danger::Safe);
        assert_eq!(remove.spec().danger, Danger::Confirm);
        assert_eq!(disable.spec().danger, Danger::Destructive);
        for operation in [add, remove, disable] {
            assert_eq!(operation.spec().capability, capability::CATALOG_MANAGE);
        }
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
            description: None,
            priority: None,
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

    #[test]
    fn giving_a_role_names_the_command_that_gives_it() {
        use magentos_contracts::{CreateRoleBindingRequest, PredefinedRole, RoleRef};

        let id = Uuid::nil();
        let give = Operation::GiveRole(CreateRoleBindingRequest {
            role: RoleRef::Predefined(PredefinedRole::Member),
            user_id: Some(UserId(id)),
            group_id: None,
            organization_id: None,
            project_id: Some(ProjectId(id)),
            agent_id: None,
        });

        assert_eq!(give.spec().capability, capability::ROLE_MANAGE);
        assert_eq!(
            give.command().unwrap(),
            format!("magentos roles give --role member --user-id {id} --project-id {id}")
        );
        assert_eq!(
            give.to_string(),
            format!("give user {id} the role member on project {id}")
        );
    }
}
