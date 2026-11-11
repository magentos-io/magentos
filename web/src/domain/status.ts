/**
 * How the console reads task and change states. The states themselves, and
 * every rule about moving between them, belong to the API.
 */
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import type { TaskListItem } from "@/gen/TaskListItem";

/** The look of a status dot. */
export type Tone =
  | "ready"
  | "claimed"
  | "proposed"
  | "validating"
  | "validated"
  | "done"
  | "stale"
  | "failed";

export const TASK_STATUSES = [
  "ready",
  "claimed",
  "running",
  "blocked",
  "change_proposed",
  "completed",
  "failed",
  "cancelled",
] as const;

export const CHANGE_STATUSES = [
  "proposed",
  "validating",
  "validated",
  "integrated",
  "stale",
  "rejected",
] as const;

const TASK_LABELS: Record<string, string> = {
  ready: "Ready",
  claimed: "Claimed",
  running: "Running",
  blocked: "Blocked",
  change_proposed: "Change proposed",
  completed: "Completed",
  failed: "Failed",
  cancelled: "Cancelled",
};

const CHANGE_LABELS: Record<string, string> = {
  proposed: "Proposed",
  validating: "Validating",
  validated: "Validated",
  integrated: "Integrated",
  stale: "Stale",
  rejected: "Rejected",
};

export const taskStatusLabel = (status: string) => TASK_LABELS[status] ?? status;
export const changeStatusLabel = (status: string) => CHANGE_LABELS[status] ?? status;

/** A lease is held while its task is claimed or running and it has not expired. */
export function leaseIsLive(
  status: string,
  lease: LeaseResponse | null,
  now: number = Date.now(),
): boolean {
  return (
    (status === "claimed" || status === "running") &&
    lease !== null &&
    new Date(lease.expires_at).getTime() > now
  );
}

/** A claimed or running task whose lease expired is stuck until someone claims
 * or releases it. */
export function leaseIsStuck(
  status: string,
  lease: LeaseResponse | null,
  now: number = Date.now(),
): boolean {
  return (
    (status === "claimed" || status === "running") &&
    lease !== null &&
    new Date(lease.expires_at).getTime() <= now
  );
}

export function taskTone(task: TaskListItem, now: number = Date.now()): Tone {
  if (leaseIsStuck(task.status, task.lease, now)) return "stale";
  switch (task.status) {
    case "claimed":
    case "running":
      return "claimed";
    case "change_proposed":
      return "proposed";
    case "blocked":
      return "stale";
    case "completed":
      return "done";
    case "failed":
      return "failed";
    default:
      return "ready";
  }
}

export function changeTone(status: string): Tone {
  switch (status) {
    case "proposed":
      return "proposed";
    case "validating":
      return "validating";
    case "validated":
      return "validated";
    case "integrated":
      return "done";
    case "stale":
      return "stale";
    case "rejected":
      return "failed";
    default:
      return "ready";
  }
}

/** Whether a task in `status` can be sent back to the queue with more attempts. */
export function taskIsRequeueable(status: string): boolean {
  return status === "failed" || status === "blocked";
}

/** Whether a change in `status` still awaits a decision. */
export function changeStatusIsOpen(status: string): boolean {
  return status === "proposed" || status === "validating" || status === "validated";
}

/** Changes that still await a decision: the review queue. */
export function changeIsOpen(change: ChangeResponse): boolean {
  return changeStatusIsOpen(change.status);
}

/** Groups for the task table, in the order an operator looks at them. */
export const TASK_GROUPS: { name: string; tone: Tone; statuses: string[] }[] = [
  { name: "Claimed", tone: "claimed", statuses: ["claimed", "running"] },
  { name: "Change proposed", tone: "proposed", statuses: ["change_proposed"] },
  { name: "Blocked", tone: "stale", statuses: ["blocked"] },
  { name: "Ready", tone: "ready", statuses: ["ready"] },
  { name: "Failed", tone: "failed", statuses: ["failed"] },
  { name: "Completed", tone: "done", statuses: ["completed"] },
  { name: "Cancelled", tone: "ready", statuses: ["cancelled"] },
];

/** Fraction of the lease still left, for the TTL bar: 0 once expired. */
export function leaseFractionLeft(
  lease: LeaseResponse | null,
  maxLeaseSeconds: number,
  now: number = Date.now(),
): number {
  if (!lease) return 0;
  const left = (new Date(lease.expires_at).getTime() - now) / 1000;
  return Math.max(0, Math.min(1, left / Math.max(1, maxLeaseSeconds)));
}
