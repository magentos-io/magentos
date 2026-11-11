/**
 * The `magentos` commands that make the same request as an action of the
 * console, for a dialog to show. `magentos_ops::Operation::command` writes
 * the same ones; `domain/integration.ts` has the review's.
 */

export const requeueCommand = (taskId: string, extraAttempts: number) =>
  `magentos tasks requeue --task-id ${taskId} --extra-attempts ${extraAttempts}`;

export const disableAgentCommand = (agentId: string) =>
  `magentos agents disable --agent-id ${agentId}`;
