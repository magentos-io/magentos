// Generated from magentos_ops::CATALOG by `cargo test -p magentos-ops`. Do not edit.

export type Danger = "safe" | "confirm" | "destructive";

export type OperationSpec = {
  id: string;
  title: string;
  capability: string;
  danger: Danger;
  /** Whether the operator steps in where agents and the worker should have got on alone. */
  intervention: boolean;
};

export const TASK_CREATE: OperationSpec = {
  id: "io.magentos.task.create",
  title: "Create task",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const ISSUE_CREATE: OperationSpec = {
  id: "io.magentos.issue.create",
  title: "Open issue",
  capability: "io.magentos.task.create",
  danger: "safe",
  intervention: false,
};

export const TASK_ACCEPT_TICKET: OperationSpec = {
  id: "io.magentos.task.accept_ticket",
  title: "Create ticket",
  capability: "io.magentos.task.create",
  danger: "safe",
  intervention: false,
};

export const TASK_UPDATE: OperationSpec = {
  id: "io.magentos.task.update",
  title: "Edit task",
  capability: "io.magentos.task.create",
  danger: "safe",
  intervention: false,
};

export const TASK_DEPEND: OperationSpec = {
  id: "io.magentos.task.depend",
  title: "Add dependency",
  capability: "io.magentos.task.create",
  danger: "safe",
  intervention: false,
};

export const TASK_UNDEPEND: OperationSpec = {
  id: "io.magentos.task.undepend",
  title: "Remove dependency",
  capability: "io.magentos.task.create",
  danger: "safe",
  intervention: false,
};

export const TASK_RELEASE: OperationSpec = {
  id: "io.magentos.task.release",
  title: "Release lease",
  capability: "io.magentos.task.release_any",
  danger: "confirm",
  intervention: true,
};

export const TASK_DELETE: OperationSpec = {
  id: "io.magentos.task.delete",
  title: "Delete task",
  capability: "io.magentos.task.delete",
  danger: "destructive",
  intervention: false,
};

export const TAG_SET: OperationSpec = {
  id: "io.magentos.tag.set",
  title: "Set tag",
  capability: "io.magentos.tag.write",
  danger: "safe",
  intervention: false,
};

export const TAG_REMOVE: OperationSpec = {
  id: "io.magentos.tag.remove",
  title: "Remove tag",
  capability: "io.magentos.tag.write",
  danger: "safe",
  intervention: false,
};

export const SECRET_SET: OperationSpec = {
  id: "io.magentos.secret.set",
  title: "Set secret",
  capability: "io.magentos.secret.manage",
  danger: "confirm",
  intervention: false,
};

export const SECRET_DELETE: OperationSpec = {
  id: "io.magentos.secret.delete",
  title: "Delete secret",
  capability: "io.magentos.secret.manage",
  danger: "destructive",
  intervention: false,
};

export const VARIABLE_SET: OperationSpec = {
  id: "io.magentos.variable.set",
  title: "Set variable",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const VARIABLE_DELETE: OperationSpec = {
  id: "io.magentos.variable.delete",
  title: "Delete variable",
  capability: "io.magentos.environment.manage",
  danger: "destructive",
  intervention: false,
};

export const ENVIRONMENT_PUT: OperationSpec = {
  id: "io.magentos.environment.put",
  title: "Save environment",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const ENVIRONMENT_DELETE: OperationSpec = {
  id: "io.magentos.environment.delete",
  title: "Delete environment",
  capability: "io.magentos.environment.manage",
  danger: "destructive",
  intervention: false,
};

export const ENVIRONMENT_ROLLBACK: OperationSpec = {
  id: "io.magentos.environment.rollback",
  title: "Roll back environment",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const DOCUMENT_SAVE: OperationSpec = {
  id: "io.magentos.document.save",
  title: "Save document",
  capability: "io.magentos.document.manage",
  danger: "confirm",
  intervention: false,
};

export const DOCUMENT_ROLLBACK: OperationSpec = {
  id: "io.magentos.document.rollback",
  title: "Roll back document",
  capability: "io.magentos.document.manage",
  danger: "confirm",
  intervention: false,
};

export const DOCUMENT_STATUS: OperationSpec = {
  id: "io.magentos.document.status",
  title: "Approve or draft document",
  capability: "io.magentos.document.manage",
  danger: "confirm",
  intervention: false,
};

export const DOCUMENT_PROPOSAL_ANSWER: OperationSpec = {
  id: "io.magentos.document.proposal.answer",
  title: "Answer document proposal",
  capability: "io.magentos.document.manage",
  danger: "confirm",
  intervention: false,
};

export const FLOW_START: OperationSpec = {
  id: "io.magentos.flow.start",
  title: "Start flow",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const FLOW_APPROVE: OperationSpec = {
  id: "io.magentos.flow.approve",
  title: "Approve flow step",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const TASK_SPLIT: OperationSpec = {
  id: "io.magentos.task.split",
  title: "Split task",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const TASK_SPLIT_ANSWER: OperationSpec = {
  id: "io.magentos.task.split.answer",
  title: "Answer split proposal",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const FEATURE_MATERIALIZE: OperationSpec = {
  id: "io.magentos.feature.materialize",
  title: "Materialize feature",
  capability: "io.magentos.task.create",
  danger: "confirm",
  intervention: false,
};

export const FEATURE_ANSWER: OperationSpec = {
  id: "io.magentos.feature.answer",
  title: "Answer feature decision",
  capability: "io.magentos.document.manage",
  danger: "safe",
  intervention: false,
};

export const ENVIRONMENT_CHANGE_APPROVE: OperationSpec = {
  id: "io.magentos.environment.change.approve",
  title: "Approve environment change",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const ENVIRONMENT_CHANGE_REJECT: OperationSpec = {
  id: "io.magentos.environment.change.reject",
  title: "Reject environment change",
  capability: "io.magentos.environment.manage",
  danger: "safe",
  intervention: false,
};

export const RUNNER_HOST_TRUST: OperationSpec = {
  id: "io.magentos.runner_host.trust",
  title: "Trust runner host",
  capability: "io.magentos.agent.manage",
  danger: "confirm",
  intervention: false,
};

export const ENVIRONMENT_SYNC_LINK_CREATE: OperationSpec = {
  id: "io.magentos.environment.sync_link.create",
  title: "Create sync link",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const ENVIRONMENT_SYNC_LINK_DELETE: OperationSpec = {
  id: "io.magentos.environment.sync_link.delete",
  title: "Delete sync link",
  capability: "io.magentos.environment.manage",
  danger: "destructive",
  intervention: false,
};

export const ENVIRONMENT_SYNC_LINK_RUN: OperationSpec = {
  id: "io.magentos.environment.sync_link.run",
  title: "Run sync link",
  capability: "io.magentos.environment.manage",
  danger: "confirm",
  intervention: false,
};

export const AGENT_DISABLE: OperationSpec = {
  id: "io.magentos.agent.disable",
  title: "Disable agent",
  capability: "io.magentos.agent.manage",
  danger: "destructive",
  intervention: false,
};

export const AGENT_DRAIN: OperationSpec = {
  id: "io.magentos.agent.drain",
  title: "Drain agent",
  capability: "io.magentos.agent.stop",
  danger: "confirm",
  intervention: false,
};

export const AGENT_RESUME: OperationSpec = {
  id: "io.magentos.agent.resume",
  title: "Resume agent",
  capability: "io.magentos.agent.stop",
  danger: "safe",
  intervention: false,
};

export const TASK_MESSAGE: OperationSpec = {
  id: "io.magentos.task.message",
  title: "Send message",
  capability: "io.magentos.attempt.steer",
  danger: "safe",
  intervention: true,
};

export const TASK_CONTROL: OperationSpec = {
  id: "io.magentos.task.control",
  title: "Control attempt",
  capability: "io.magentos.attempt.steer",
  danger: "safe",
  intervention: true,
};

export const CHANGE_APPROVE: OperationSpec = {
  id: "io.magentos.change.approve",
  title: "Approve change",
  capability: "io.magentos.change.review",
  danger: "confirm",
  intervention: true,
};

export const CHANGE_REJECT: OperationSpec = {
  id: "io.magentos.change.reject",
  title: "Reject change",
  capability: "io.magentos.change.review",
  danger: "confirm",
  intervention: true,
};

export const TASK_REQUEUE: OperationSpec = {
  id: "io.magentos.task.requeue",
  title: "Requeue task",
  capability: "io.magentos.task.requeue",
  danger: "confirm",
  intervention: true,
};

export const DELIVERY_RETRY: OperationSpec = {
  id: "io.magentos.delivery.retry",
  title: "Retry dead letter",
  capability: "io.magentos.delivery.manage",
  danger: "confirm",
  intervention: false,
};

export const CATALOG_CREATE: OperationSpec = {
  id: "io.magentos.catalog.create",
  title: "Create",
  capability: "io.magentos.catalog.manage",
  danger: "safe",
  intervention: false,
};

export const CATALOG_RENAME: OperationSpec = {
  id: "io.magentos.catalog.rename",
  title: "Rename",
  capability: "io.magentos.catalog.manage",
  danger: "safe",
  intervention: false,
};

export const PROJECT_UPDATE: OperationSpec = {
  id: "io.magentos.project.update",
  title: "Edit project",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const REPOSITORY_UPDATE: OperationSpec = {
  id: "io.magentos.repository.update",
  title: "Edit repository",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const CATALOG_MOVE: OperationSpec = {
  id: "io.magentos.catalog.move",
  title: "Move",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const CATALOG_DELETE: OperationSpec = {
  id: "io.magentos.catalog.delete",
  title: "Delete",
  capability: "io.magentos.catalog.manage",
  danger: "destructive",
  intervention: false,
};

export const GROUP_MEMBER_ADD: OperationSpec = {
  id: "io.magentos.group.member.add",
  title: "Add to group",
  capability: "io.magentos.catalog.manage",
  danger: "safe",
  intervention: false,
};

export const GROUP_MEMBER_REMOVE: OperationSpec = {
  id: "io.magentos.group.member.remove",
  title: "Remove from group",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const ACCOUNT_DISABLE: OperationSpec = {
  id: "io.magentos.account.disable",
  title: "Disable account",
  capability: "io.magentos.catalog.manage",
  danger: "destructive",
  intervention: false,
};

export const ACCESS_GRANT: OperationSpec = {
  id: "io.magentos.access.grant",
  title: "Grant capability",
  capability: "io.magentos.access.manage",
  danger: "confirm",
  intervention: false,
};

export const ACCESS_REVOKE: OperationSpec = {
  id: "io.magentos.access.revoke",
  title: "Revoke grant",
  capability: "io.magentos.access.manage",
  danger: "confirm",
  intervention: false,
};

export const ACCESS_ANSWER: OperationSpec = {
  id: "io.magentos.access.answer",
  title: "Answer request",
  capability: "io.magentos.access.manage",
  danger: "confirm",
  intervention: false,
};

export const ACCESS_DELEGATION: OperationSpec = {
  id: "io.magentos.access.delegation",
  title: "Switch agent requests",
  capability: "io.magentos.delegation.manage",
  danger: "confirm",
  intervention: false,
};

export const KIT_SETTINGS: OperationSpec = {
  id: "io.magentos.kit.settings",
  title: "Set kit settings",
  capability: "io.magentos.kit.manage",
  danger: "confirm",
  intervention: false,
};

export const ROLE_DEFINE: OperationSpec = {
  id: "io.magentos.role.define",
  title: "Define role",
  capability: "io.magentos.role.manage",
  danger: "safe",
  intervention: false,
};

export const ROLE_EDIT: OperationSpec = {
  id: "io.magentos.role.edit",
  title: "Edit role",
  capability: "io.magentos.role.manage",
  danger: "confirm",
  intervention: false,
};

export const ROLE_DELETE: OperationSpec = {
  id: "io.magentos.role.delete",
  title: "Delete role",
  capability: "io.magentos.role.manage",
  danger: "destructive",
  intervention: false,
};

export const ROLE_GIVE: OperationSpec = {
  id: "io.magentos.role.give",
  title: "Give role",
  capability: "io.magentos.role.manage",
  danger: "confirm",
  intervention: false,
};

export const ROLE_TAKE_BACK: OperationSpec = {
  id: "io.magentos.role.take_back",
  title: "Take back role",
  capability: "io.magentos.role.manage",
  danger: "confirm",
  intervention: false,
};

export const INSTRUCTION_APPROVE: OperationSpec = {
  id: "io.magentos.instruction.approve",
  title: "Approve instruction",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const INSTRUCTION_DELETE: OperationSpec = {
  id: "io.magentos.instruction.delete",
  title: "Delete instruction",
  capability: "io.magentos.catalog.manage",
  danger: "destructive",
  intervention: false,
};

export const INSTRUCTION_ASSIGN: OperationSpec = {
  id: "io.magentos.instruction.assign",
  title: "Assign instruction",
  capability: "io.magentos.catalog.manage",
  danger: "safe",
  intervention: false,
};

export const INSTRUCTION_LOCK: OperationSpec = {
  id: "io.magentos.instruction.lock",
  title: "Lock instruction",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const INSTRUCTION_UNASSIGN: OperationSpec = {
  id: "io.magentos.instruction.unassign",
  title: "Unassign instruction",
  capability: "io.magentos.catalog.manage",
  danger: "confirm",
  intervention: false,
};

export const CATALOG: readonly OperationSpec[] = [TASK_CREATE, ISSUE_CREATE, TASK_ACCEPT_TICKET, TASK_UPDATE, TASK_DEPEND, TASK_UNDEPEND, TASK_RELEASE, TASK_DELETE, TAG_SET, TAG_REMOVE, SECRET_SET, SECRET_DELETE, VARIABLE_SET, VARIABLE_DELETE, ENVIRONMENT_PUT, ENVIRONMENT_DELETE, ENVIRONMENT_ROLLBACK, DOCUMENT_SAVE, DOCUMENT_ROLLBACK, DOCUMENT_STATUS, DOCUMENT_PROPOSAL_ANSWER, FLOW_START, FLOW_APPROVE, TASK_SPLIT, TASK_SPLIT_ANSWER, FEATURE_MATERIALIZE, FEATURE_ANSWER, ENVIRONMENT_CHANGE_APPROVE, ENVIRONMENT_CHANGE_REJECT, RUNNER_HOST_TRUST, ENVIRONMENT_SYNC_LINK_CREATE, ENVIRONMENT_SYNC_LINK_DELETE, ENVIRONMENT_SYNC_LINK_RUN, AGENT_DISABLE, AGENT_DRAIN, AGENT_RESUME, TASK_MESSAGE, TASK_CONTROL, CHANGE_APPROVE, CHANGE_REJECT, TASK_REQUEUE, DELIVERY_RETRY, CATALOG_CREATE, CATALOG_RENAME, PROJECT_UPDATE, REPOSITORY_UPDATE, CATALOG_MOVE, CATALOG_DELETE, GROUP_MEMBER_ADD, GROUP_MEMBER_REMOVE, ACCOUNT_DISABLE, ACCESS_GRANT, ACCESS_REVOKE, ACCESS_ANSWER, ACCESS_DELEGATION, KIT_SETTINGS, ROLE_DEFINE, ROLE_EDIT, ROLE_DELETE, ROLE_GIVE, ROLE_TAKE_BACK, INSTRUCTION_APPROVE, INSTRUCTION_DELETE, INSTRUCTION_ASSIGN, INSTRUCTION_LOCK, INSTRUCTION_UNASSIGN];
