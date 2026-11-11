/**
 * What an agent is doing, as far as the console can tell from the tasks and
 * changes it read. The same reading as the TUI's agents view.
 */
import type { AgentResponse } from "@/gen/AgentResponse";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { renewBefore } from "./attention";
import type { Tone } from "./status";

export type Activity =
  | { kind: "disabled"; since: number }
  /** Holds a lease that ran out. */
  | { kind: "lapsed"; task: TaskListItem }
  /** Holds a lease and let the time to renew pass. */
  | { kind: "silent"; task: TaskListItem }
  | { kind: "working"; task: TaskListItem }
  /** Has a change waiting for review. */
  | { kind: "waiting"; change: ChangeResponse }
  | { kind: "idle" };

export type ActivityKind = Activity["kind"];

export const ACTIVITY_LABEL: Record<ActivityKind, string> = {
  disabled: "disabled",
  lapsed: "lease expired",
  silent: "silent",
  working: "working",
  waiting: "awaiting review",
  idle: "idle",
};

export const ACTIVITY_TONE: Record<ActivityKind, Tone> = {
  disabled: "ready",
  lapsed: "stale",
  silent: "stale",
  working: "claimed",
  waiting: "proposed",
  idle: "ready",
};

/** The task `agent` holds a lease on, among `tasks`. */
export function heldBy(agent: AgentResponse, tasks: TaskListItem[]): TaskListItem | null {
  return (
    tasks.find(
      (task) =>
        (task.status === "claimed" || task.status === "running") &&
        task.lease?.holder_id === agent.id,
    ) ?? null
  );
}

/** What `agent` is doing at `now`. `openChanges` reads oldest first. */
export function activityOf(
  agent: AgentResponse,
  tasks: TaskListItem[],
  openChanges: ChangeResponse[],
  now: number,
): Activity {
  if (agent.disabled_at) return { kind: "disabled", since: Date.parse(agent.disabled_at) };
  const task = heldBy(agent, tasks);
  if (task?.lease) {
    if (Date.parse(task.lease.expires_at) <= now) return { kind: "lapsed", task };
    const due = renewBefore(task.lease);
    return due !== null && due <= now ? { kind: "silent", task } : { kind: "working", task };
  }
  const waiting = [...openChanges].reverse().find((change) => change.proposed_by === agent.id);
  return waiting ? { kind: "waiting", change: waiting } : { kind: "idle" };
}
