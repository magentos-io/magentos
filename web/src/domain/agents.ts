/**
 * What an agent is doing, as far as the console can tell from the tasks and
 * changes it read. The same reading as the TUI's agents view.
 */
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { renewBefore } from "./attention";
import { age, changeLabel } from "./format";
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

/** `6h` from `now` to `until`, `0s` once past. */
const inTime = (until: string, now: number) => age(new Date(now), Date.parse(until));

/** One line on what the agent is doing, for its card. */
export function activityLine(activity: Activity, now: number): string {
  switch (activity.kind) {
    case "disabled":
      return `Disabled ${age(new Date(activity.since), now)} ago: its tokens no longer work.`;
    case "lapsed":
      return `Lease on “${activity.task.title}” expired ${activity.task.lease ? age(activity.task.lease.expires_at, now) : ""} ago`;
    case "silent":
      return `Holds “${activity.task.title}” but has not renewed in time`;
    case "working":
      return `Working on “${activity.task.title}”${activity.task.lease ? ` · ${inTime(activity.task.lease.expires_at, now)} of lease left` : ""}`;
    case "waiting":
      return `Proposed ${changeLabel(activity.change.id)} · ${activity.change.status}`;
    case "idle":
      return "Idle: waits for a task it matches.";
  }
}

/** A token that still works at `now`. */
export const tokenIsLive = (token: AgentTokenResponse, now: number) =>
  !token.revoked_at && (token.expires_at === null || Date.parse(token.expires_at) > now);

/** `1 token · expires in 6h`, from the agent's keys at the identity service. */
export function tokenSummary(tokens: readonly AgentTokenResponse[] | undefined, now: number) {
  if (tokens === undefined) return "Reading tokens…";
  const live = tokens.filter((token) => tokenIsLive(token, now));
  if (live.length === 0) return "No working token";
  const count = `${live.length} token${live.length === 1 ? "" : "s"}`;
  const expiries = live.flatMap((token) => (token.expires_at ? [token.expires_at] : []));
  if (expiries.length < live.length) return `${count} · one never expires`;
  const soonest = expiries.reduce((a, b) => (Date.parse(a) <= Date.parse(b) ? a : b));
  return `${count} · ${live.length === 1 ? "expires" : "next expires"} in ${inTime(soonest, now)}`;
}
