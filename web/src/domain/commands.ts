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
