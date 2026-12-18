/**
 * The `magentos` commands that make the same request as an action of the
 * console, for a dialog to show. `magentos_ops::Operation::command` writes
 * the same ones; `domain/integration.ts` has the review's.
 */

import type { UpdateTaskRequest } from "@/gen/UpdateTaskRequest";

export const requeueCommand = (taskId: string, extraAttempts: number) =>
  `magentos tasks requeue --task-id ${taskId} --extra-attempts ${extraAttempts}`;

export const disableAgentCommand = (agentId: string) =>
  `magentos agents disable --agent-id ${agentId}`;

/** Quotes `text` for a POSIX shell when it needs it, as the catalog does. */
const quoted = (text: string) =>
  /^[A-Za-z0-9_./:@=-]+$/.test(text) ? text : `'${text.replaceAll("'", String.raw`'\''`)}'`;

export const updateTaskCommand = (taskId: string, change: UpdateTaskRequest) =>
  [
    `magentos tasks update --task-id ${taskId}`,
    change.title != null && `--title ${quoted(change.title)}`,
    change.description != null && "--description-file description.md",
    change.priority != null && `--priority ${change.priority}`,
  ]
    .filter(Boolean)
    .join(" ");

export const createGroupCommand = (organizationId: string, name: string, parentId: string | null) =>
  [
    `magentos groups create --organization-id ${organizationId}`,
    parentId && `--parent-group-id ${parentId}`,
    `--name ${quoted(name)}`,
  ]
    .filter(Boolean)
    .join(" ");

export const renameGroupCommand = (groupId: string, name: string) =>
  `magentos rename group ${groupId} ${quoted(name)}`;

export const moveGroupCommand = (groupId: string, parentId: string | null) =>
  parentId
    ? `magentos move group ${groupId} --parent-group-id ${parentId}`
    : `magentos move group ${groupId} --top`;

export const deleteGroupCommand = (groupId: string, force: boolean) =>
  `magentos delete group ${groupId}${force ? " --force" : ""}`;

export const groupMemberCommand = (verb: "add" | "remove", groupId: string, userId: string) =>
  `magentos groups ${verb}-member --group-id ${groupId} --user-id ${userId}`;

export const defineRoleCommand = (name: string, description: string, permissions: string[]) =>
  [
    `magentos roles define --name ${quoted(name)}`,
    description && `--description ${quoted(description)}`,
    ...permissions.map((permission) => `--permission ${permission}`),
  ]
    .filter(Boolean)
    .join(" ");

export const editRoleCommand = (
  roleId: string,
  change: { name: string; description: string; permissions: string[] },
) =>
  [
    `magentos roles edit --role-id ${roleId}`,
    `--name ${quoted(change.name)}`,
    `--description ${quoted(change.description)}`,
    ...change.permissions.map((permission) => `--permission ${permission}`),
  ].join(" ");

export const deleteRoleCommand = (roleId: string) => `magentos roles delete --role-id ${roleId}`;

export const giveRoleCommand = (give: {
  role: string;
  holder: { kind: "user" | "group"; id: string };
  scope: { kind: "organization" | "project" | "agent"; id: string };
}) =>
  `magentos roles give --role ${give.role} --${give.holder.kind}-id ${give.holder.id} --${give.scope.kind}-id ${give.scope.id}`;

export const takeBackRoleCommand = (bindingId: string) =>
  `magentos roles take-back --binding-id ${bindingId}`;

export const inviteCommand = (email: string, displayName: string) =>
  `magentos users create --email ${quoted(email)} --name ${quoted(displayName)}`;

export const disableAccountCommand = (userId: string) =>
  `magentos users disable --user-id ${userId}`;

export const enrollCommand = (
  projectId: string,
  agent: { name: string; harness?: string; model?: string; ttl: string },
) =>
  [
    `magentos agents enroll ${quoted(agent.name)} --project-id ${projectId}`,
    agent.harness && `--harness ${quoted(agent.harness)}`,
    agent.model && `--model ${quoted(agent.model)}`,
    `--ttl ${agent.ttl}`,
  ]
    .filter(Boolean)
    .join(" ");

/** The CLI flag of a secret's scope, from the path segment the API names it by. */
const SECRET_SCOPE_FLAG = {
  organizations: "organization",
  users: "user",
  projects: "project",
  repositories: "repository",
} as const;

export const setSecretCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
  exposure: string,
) =>
  `magentos secrets set ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId} --exposure ${exposure} --value-file <file>`;

export const deleteSecretCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
) => `magentos secrets delete ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId}`;

const environmentFlag = (environment: string | null) =>
  environment ? ` --environment ${environment}` : "";

export const setVariableCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
  environment: string | null,
) =>
  `magentos variables set ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId}${environmentFlag(environment)} --value <value>`;

export const deleteVariableCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
  environment: string | null,
) =>
  `magentos variables delete ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId}${environmentFlag(environment)}`;

export const putEnvironmentCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
  agentVariables: string,
  agentSecrets: string,
) =>
  `magentos environments put ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId} --agent-variables ${agentVariables.replace("_", "-")} --agent-secrets ${agentSecrets.replace("_", "-")}`;

export const deleteEnvironmentCommand = (
  scope: keyof typeof SECRET_SCOPE_FLAG,
  ownerId: string,
  name: string,
) => `magentos environments delete ${name} --${SECRET_SCOPE_FLAG[scope]} ${ownerId}`;

export const retryDeadLetterCommand = (deliveryId: string) =>
  `magentos dead-letters retry --delivery-id ${deliveryId}`;
