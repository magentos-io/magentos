import { ACTOR_COLORS, summarizeEntry } from "@/domain/describe";
import { clock } from "@/domain/format";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import { useWorkspace } from "@/workspace/context";

export function actorLabel(
  entry: ChangeLogEntry,
  agentName: (id: string | null) => string,
): string {
  switch (entry.actor_kind) {
    case "agent":
      return agentName(entry.actor);
    case "worker":
      return "outbox worker";
    case "operator":
      return entry.actor ? `operator · ${entry.actor.slice(0, 8)}` : "operator";
    case "user":
      return entry.actor ? `user · ${entry.actor.slice(0, 8)}` : "user";
    default:
      return "manual SQL";
  }
}

export function ActorKindBadge({ kind }: { kind: ChangeLogEntry["actor_kind"] }) {
  const color = ACTOR_COLORS[kind ?? ""] ?? "var(--faint)";
  return (
    <span
      className="rounded-[4px] border px-[5px] text-[10px] leading-4 font-semibold tracking-[0.04em] uppercase"
      style={{ color, borderColor: color }}
    >
      {kind ?? "sql"}
    </span>
  );
}

/** A compact history line for detail panes. */
export function HistoryLine({ entry }: { entry: ChangeLogEntry }) {
  const { agentName } = useWorkspace();
  return (
    <div className="grid grid-cols-[58px_1fr] gap-2 text-xs">
      <span className="font-mono text-faint">{clock(entry.occurred_at)}</span>
      <span className="min-w-0 text-soft">
        <span className="font-mono text-[11px] text-muted-foreground">
          {entry.operation ?? entry.table} · {actorLabel(entry, agentName)}
        </span>
        <br />
        <span className="break-words">
          {entry.table} {entry.change}: {summarizeEntry(entry)}
        </span>
      </span>
    </div>
  );
}
