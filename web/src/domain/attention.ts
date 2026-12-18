/**
 * What waits on the operator, worked out from the tasks and changes the
 * console already read. It is the same list as the TUI's "Needs you"
 * (magentos-tui, `core/attention.rs`); it decides nothing, the API does.
 */
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { taskLabel } from "./format";
import { changeIsOpen } from "./status";

/** Why something needs the operator, most urgent first. */
export type NeedKind = "stuck" | "silent" | "approve" | "failed" | "blocked" | "review";

export type Need = {
  kind: NeedKind;
  taskId: string;
  /** The task's title, or its short ID when the task is not listed. */
  title: string;
  /** When the situation began, in milliseconds: the oldest sorts first. */
  since: number;
  /** The task, when it is listed. */
  task: TaskListItem | null;
  /** The lease of a stuck or silent task. */
  lease: LeaseResponse | null;
  /** The change waiting for review. */
  changeId: string | null;
  changeStatus: string | null;
};

/** Task states in which a live lease is expected. */
const LEASED = ["claimed", "running"];

const RANK: Record<NeedKind, number> = {
  stuck: 0,
  silent: 1,
  // Checks passed: only the operator stands between the change and its merge.
  approve: 2,
  failed: 3,
  blocked: 4,
  review: 5,
};

/** When the holder of `lease` should have renewed it, in milliseconds: the
 * last third of the duration granted at its last call. Null without
 * `renewed_at`. Mirrors `LeaseResponse::renew_before` in magentos-contracts. */
export function renewBefore(lease: LeaseResponse): number | null {
  if (lease.renewed_at === null) return null;
  const expires = Date.parse(lease.expires_at);
  const granted = Math.floor((expires - Date.parse(lease.renewed_at)) / 1000);
  return expires - Math.trunc(granted / 3) * 1000;
}

/** What tells one silent lease from the next one on the same task. */
export const waitKey = (taskId: string, epoch: number) => `${taskId}:${epoch}`;

function leaseNeed(task: TaskListItem, now: number): Pick<Need, "kind" | "since"> | null {
  const lease = task.lease;
  if (!lease || !LEASED.includes(task.status)) return null;
  const expires = Date.parse(lease.expires_at);
  if (expires <= now) return { kind: "stuck", since: expires };
  const due = renewBefore(lease);
  if (due !== null && due <= now) return { kind: "silent", since: due };
  return null;
}

/**
 * Everything that waits on the operator at `now`, most urgent first, then
 * oldest first. `waiting` holds the silent leases the operator chose to let
 * lapse (see `waitKey`): they leave the list until they do.
 */
export function needsYou(
  tasks: TaskListItem[],
  openChanges: ChangeResponse[],
  now: number,
  waiting: ReadonlySet<string> = new Set(),
): Need[] {
  const byId = new Map(tasks.map((task) => [task.id, task]));
  const needs: Need[] = [];

  for (const task of tasks) {
    const base = { taskId: task.id, title: task.title, task, changeId: null, changeStatus: null };
    if (task.status === "failed" || task.status === "blocked") {
      needs.push({
        ...base,
        kind: task.status,
        since: Date.parse(task.created_at),
        lease: null,
      });
      continue;
    }
    const need = leaseNeed(task, now);
    if (!need || !task.lease) continue;
    if (need.kind === "silent" && waiting.has(waitKey(task.id, task.lease.epoch))) continue;
    needs.push({ ...base, ...need, lease: task.lease });
  }

  for (const change of openChanges) {
    if (!changeIsOpen(change)) continue;
    const task = byId.get(change.task_id) ?? null;
    needs.push({
      kind: change.status === "validated" ? "approve" : "review",
      taskId: change.task_id,
      title: task?.title ?? taskLabel(change.task_id),
      since: Date.parse(change.created_at),
      task,
      lease: null,
      changeId: change.id,
      changeStatus: change.status,
    });
  }

  return needs.sort((a, b) => RANK[a.kind] - RANK[b.kind] || a.since - b.since);
}

/** What tells one need from the next, across refreshes: the same silent lease stays the same need. */
export function needKey(need: Need): string {
  return `${need.kind}:${need.changeId ?? need.taskId}:${need.lease?.epoch ?? ""}`;
}

/** The needs `seen` does not hold yet: what to tell the operator about. */
export function freshNeeds(needs: readonly Need[], seen: ReadonlySet<string>): Need[] {
  return needs.filter((need) => !seen.has(needKey(need)));
}

/** The title of the browser tab: the count first, so a pinned tab still shows it. */
export function titleWith(count: number, base: string): string {
  return count > 0 ? `(${count > 99 ? "99+" : count}) ${base}` : base;
}

/** What to say of a need, in a notification or a toast. */
export function needHeadline(need: Need, holder?: string): string {
  const who = holder ?? "An agent";
  switch (need.kind) {
    case "stuck":
      return `${who} lost its lease on “${need.title}”`;
    case "silent":
      return `${who} went quiet on “${need.title}”`;
    case "approve":
      return `Ready to approve: “${need.title}”`;
    case "review":
      return `A change waits for review: “${need.title}”`;
    case "failed":
      return `Failed: “${need.title}”`;
    case "blocked":
      return `Blocked: “${need.title}”`;
  }
}
