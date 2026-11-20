/** One-line descriptions of change log entries and commits, for live panels
 * and tables. They describe what the API recorded; they decide nothing. */
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { JsonValue } from "@/gen/serde_json/JsonValue";
import { changeLabel, shortSha, taskLabel } from "./format";

/** Fields every update moves, which say nothing on their own. */
const NOISE = new Set(["version", "updated_at"]);

function field(row: JsonValue | null, name: string): JsonValue | undefined {
  return row && typeof row === "object" && !Array.isArray(row) ? row[name] : undefined;
}

function show(value: JsonValue | undefined): string {
  if (value === null || value === undefined) return "∅";
  if (typeof value === "string") {
    if (/^[0-9a-f]{40,64}$/i.test(value)) return shortSha(value);
    if (/^\d{4}-\d{2}-\d{2}T/.test(value)) return value.slice(11, 16);
    return value.length > 24 ? `${value.slice(0, 23)}…` : value;
  }
  if (typeof value === "object") return "{…}";
  return String(value);
}

/** `status ready → claimed · epoch 1 → 2` for an update; for an insert or a
 * delete, the row's most telling fields. */
export function summarizeEntry(entry: ChangeLogEntry): string {
  if (entry.change === "update") {
    const parts = Object.entries(entry.delta)
      .filter(([name]) => !NOISE.has(name))
      .map(([name, change]) => `${name} ${show(change.before)} → ${show(change.after)}`);
    return parts.join(" · ") || "no visible field changed";
  }
  const row = entry.change === "insert" ? entry.after : entry.before;
  const verb = entry.change === "insert" ? "created" : "deleted";
  const telling = ["title", "name", "key", "status", "epoch", "branch"]
    .map((name) => [name, field(row, name)] as const)
    .filter(([, value]) => value !== undefined && value !== null)
    .slice(0, 2)
    .map(([name, value]) => `${name} ${show(value)}`);
  return [verb, ...telling].join(" · ");
}

export type CommitLine = {
  text: string;
  /** The operation and who ran it, such as `tasks.claim · codex-3`. */
  actor: string;
  actorKind: ChangeLogEntry["actor_kind"];
};

/** One line for a committed transaction, named after its command. */
export function describeCommit(
  commit: ChangeLogCommit,
  agentName: (id: string | null) => string,
): CommitLine {
  const first = commit.entries[0];
  const operation = commit.entries.find((entry) => entry.operation)?.operation ?? null;
  const task = commit.entries.find((entry) => entry.table === "tasks");
  const lease = commit.entries.find((entry) => entry.table === "leases");
  const change = commit.entries.find((entry) => entry.table === "changes");
  const taskId = task?.record_key ?? (lease ? String(field(lease.after, "resource_id") ?? "") : "");
  const epoch = lease ? field(lease.after, "epoch") : undefined;
  const subject = taskId ? taskLabel(taskId) : "";

  const texts: Record<string, string> = {
    "tasks.create": `Task created · ${subject}`,
    "tasks.claim": `Task claimed · ${subject} ep ${show(epoch)}`,
    "tasks.renew": `Lease renewed · ${subject} ep ${show(epoch)}`,
    "tasks.release": `Lease released · ${subject}`,
    "changes.propose": `Change proposed · ${change ? changeLabel(change.record_key) : subject}`,
  };
  const text =
    (operation && texts[operation]) ??
    (first
      ? `${first.table} ${first.change}${first.change === "update" ? `: ${summarizeEntry(first)}` : ""}`
      : "empty commit");

  const actorKind = first?.actor_kind ?? null;
  const who =
    actorKind === "agent"
      ? agentName(first?.actor ?? null)
      : actorKind === "worker"
        ? "worker"
        : actorKind === "operator"
          ? "operator"
          : actorKind === "user"
            ? "user"
            : "manual SQL";
  return { text, actor: `${operation ?? first?.table ?? "?"} · ${who}`, actorKind };
}

export const ACTOR_COLORS: Record<string, string> = {
  agent: "var(--status-claimed)",
  worker: "var(--muted-foreground)",
  operator: "var(--status-validating)",
  user: "var(--status-validating)",
};
