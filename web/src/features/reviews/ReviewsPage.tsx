/**
 * Reviews: what the agents proposed and still waits on a decision, one card a
 * change, with its checks and size, its diff on demand, and the two decisions.
 */
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useChangeDiff, useChangeIntegration } from "@/api/queries";
import { AgentCharacter, tintOf } from "@/components/agent/AgentCharacter";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { ChangeVerification } from "@/components/ChangeVerification";
import { DiffView } from "@/components/DiffView";
import { ReviewChangeDialog, type Verdict } from "@/components/operations/ReviewChangeDialog";
import { BUTTON, CARD, PAGE } from "@/components/ui/layout";
import { age, changeLabel } from "@/domain/format";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import { CHANGE_APPROVE, CHANGE_REJECT } from "@/gen/ops";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

export function ReviewsPage() {
  const { openChanges, tasks } = useAtelier();
  const { projectId } = useWorkspace();
  const titles = new Map(tasks.map((task) => [task.id, task.title]));
  // Oldest first: the one waiting longest is decided first.
  const queue = [...openChanges].sort(
    (a, b) => Date.parse(a.created_at) - Date.parse(b.created_at),
  );
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">
        What the agents proposed. One decision per card: integrate it, or send it back with a note.
      </p>
      {projectId === null ? null : queue.length === 0 ? (
        <div className={`${CARD} flex flex-col items-center gap-3 px-6 py-10 text-center`}>
          <AgentCharacter phase="idle" tint="#0e8a7e" size={96} />
          <p className="m-0 text-sm text-muted-foreground">
            Nothing to review. The agents are on it.
          </p>
        </div>
      ) : (
        <div className="flex flex-col gap-3.5">
          {queue.map((change) => (
            <ReviewCard key={change.id} change={change} title={titles.get(change.task_id)} />
          ))}
        </div>
      )}
      <Link
        to="/changes"
        search={{ status: "all" }}
        className="self-start text-[13px] font-semibold"
      >
        Every change, decided ones included →
      </Link>
    </div>
  );
}

const CHECK = {
  passed: "bg-[#e1f3f0] text-[#0a5e56]",
  failed: "bg-[#fdecec] text-[#b4232a]",
  pending: "bg-background text-soft",
} as const;

function checkState(status: string, conclusion: string | null): keyof typeof CHECK {
  if (status !== "completed") return "pending";
  return conclusion === "success" || conclusion === "neutral" || conclusion === "skipped"
    ? "passed"
    : "failed";
}

function ReviewCard({ change, title }: { change: ChangeResponse; title: string | undefined }) {
  const { agentName, offers } = useWorkspace();
  const { now } = useAtelier();
  const [showDiff, setShowDiff] = useState(false);
  const [verdict, setVerdict] = useState<Verdict | null>(null);
  const integration = useChangeIntegration(change.id);
  const diff = useChangeDiff(change.id);
  const files = diff.data?.files ?? [];
  const additions = files.reduce((sum, file) => sum + file.additions, 0);
  const deletions = files.reduce((sum, file) => sum + file.deletions, 0);
  const checks = integration.data?.checks ?? [];

  return (
    <article className={`${CARD} flex flex-col gap-4 p-[18px]`}>
      <div className="flex flex-wrap items-center gap-4">
        <AgentCharacter phase="finished" tint={tintOf(change.proposed_by)} size={56} />
        <div className="flex min-w-0 flex-[999_1_320px] flex-col gap-1.5">
          <h2 className="m-0 font-display text-base leading-[1.3] font-semibold">
            {title ?? changeLabel(change.id)}
          </h2>
          <span className="text-xs text-muted-foreground">
            {agentName(change.proposed_by)} · <span className="font-mono">{change.branch}</span> ·{" "}
            {diff.data ? (
              <>
                <span className="font-semibold text-[#0a5e56]">+{additions}</span>{" "}
                <span className="font-semibold text-[#b4232a]">−{deletions}</span> · {files.length}{" "}
                file{files.length === 1 ? "" : "s"}
              </>
            ) : (
              "reading the diff…"
            )}{" "}
            · proposed {age(change.created_at, now)} ago
          </span>
          <div className="flex flex-wrap gap-1.5">
            {checks.length === 0 && (
              <span
                className={cn(
                  "rounded-full px-2 py-[3px] text-[11px] font-semibold",
                  CHECK.pending,
                )}
              >
                {integration.isPending ? "Reading checks…" : "No check reported yet"}
              </span>
            )}
            {checks.map((check) => {
              const state = checkState(check.status, check.conclusion);
              return (
                <span
                  key={`${check.name}-${check.commit_sha}`}
                  className={cn(
                    "rounded-full px-2 py-[3px] text-[11px] font-semibold",
                    CHECK[state],
                  )}
                >
                  {state === "passed" ? "✓" : state === "failed" ? "✗" : "…"} {check.name}
                </span>
              );
            })}
          </div>
        </div>
        <div className="flex flex-[1_1_260px] flex-wrap justify-end gap-2">
          <button
            type="button"
            className={BUTTON}
            aria-expanded={showDiff}
            onClick={() => setShowDiff((shown) => !shown)}
          >
            {showDiff ? "Hide the diff" : "See the diff"}
          </button>
          {offers(CHANGE_REJECT) && (
            <button type="button" className={BUTTON} onClick={() => setVerdict("reject")}>
              Send back
            </button>
          )}
          {offers(CHANGE_APPROVE) && (
            <button
              type="button"
              onClick={() => setVerdict("approve")}
              className="min-h-11 cursor-pointer rounded-[10px] border-0 bg-[#0e8a7e] px-4 font-[inherit] text-[13px] font-semibold text-white hover:bg-[#0a5e56]"
            >
              Integrate
            </button>
          )}
        </div>
      </div>
      <ChangeVerification changeId={change.id} open />
      {showDiff && (
        <div className="overflow-hidden rounded-xl border border-border">
          <DiffView changeId={change.id} />
        </div>
      )}
      {verdict && (
        <ReviewChangeDialog
          change={change}
          verdict={verdict}
          open
          onOpenChange={(open) => !open && setVerdict(null)}
        />
      )}
    </article>
  );
}
