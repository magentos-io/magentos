import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { useChangeIntegration, useChanges, useResourceLog, useTasks } from "@/api/queries";
import { ChangeStanding } from "@/components/ChangeStanding";
import { DiffView } from "@/components/DiffView";
import { HistoryLine } from "@/components/LogEntry";
import { ReviewChangeDialog, type Verdict } from "@/components/operations/ReviewChangeDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import { Prop } from "@/components/ui/prop";
import { Segmented } from "@/components/ui/segmented";
import { StatusDot } from "@/components/ui/status-dot";
import { age, changeLabel, dateTime, shortSha, taskLabel } from "@/domain/format";
import { changeIsOpen, changeStatusIsOpen, changeStatusLabel, changeTone } from "@/domain/status";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import { CHANGE_APPROVE, CHANGE_REJECT } from "@/gen/ops";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { CODE_READ, LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

import type { ChangeFilter } from "./search-params";

const FILTERS: {
  value: ChangeFilter;
  label: string;
  match: (change: ChangeResponse) => boolean;
}[] = [
  { value: "open", label: "Open", match: changeIsOpen },
  { value: "stale", label: "Stale", match: (change) => change.status === "stale" },
  { value: "integrated", label: "Integrated", match: (change) => change.status === "integrated" },
  { value: "rejected", label: "Rejected", match: (change) => change.status === "rejected" },
  { value: "all", label: "All", match: () => true },
];

const ROW =
  "grid grid-cols-[18px_84px_minmax(200px,1fr)_130px_150px_72px_44px] items-center gap-2.5";

export function ChangesPage() {
  const { status = "open", change: selectedId } = useSearch({ from: "/changes" });
  const navigate = useNavigate({ from: "/changes" });
  const { projectId, agentName, offers } = useWorkspace();
  const now = useNow(30_000);
  const changes = useChanges(projectId);
  const tasks = useTasks(projectId);
  const [review, setReview] = useState<Verdict | null>(null);
  const titles = new Map((tasks.data?.tasks ?? []).map((task) => [task.id, task.title]));
  const repositories = new Map(
    (tasks.data?.tasks ?? []).map((task) => [task.id, task.repository_id]),
  );

  const all = changes.data?.changes ?? [];
  const filter = FILTERS.find((candidate) => candidate.value === status) ?? FILTERS[0];
  // The review queue reads oldest first: whoever waited longest goes first.
  const shown = all.filter(filter?.match ?? (() => true));
  const selected = all.find((change) => change.id === selectedId) ?? shown[0] ?? null;
  const index = selected ? shown.indexOf(selected) : -1;

  // The integration's status is the fresher of the two; the API still judges.
  const integration = useChangeIntegration(selected?.id ?? null);
  const reviewable =
    selected !== null && changeStatusIsOpen(integration.data?.status ?? selected.status);
  const canApprove = reviewable && offers(CHANGE_APPROVE);
  const canReject = reviewable && offers(CHANGE_REJECT);

  const select = (change: ChangeResponse | undefined) => {
    if (change)
      void navigate({ search: (prev) => ({ ...prev, change: change.id }), replace: true });
  };
  useHotkeys({
    j: () => select(shown[index + 1]),
    k: () => select(shown[index - 1]),
    enter: () => {
      if (selected) void navigate({ to: "/tasks/$taskId", params: { taskId: selected.task_id } });
    },
    a: () => {
      if (canApprove) setReview("approve");
    },
    x: () => {
      if (canReject) setReview("reject");
    },
  });

  return (
    <div className="flex flex-col gap-4 px-[clamp(16px,3vw,40px)] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Changes</h1>
        <span className="text-xs text-muted-foreground">
          a change is the immutable pair of a task's base and the result commit the Git host
          confirmed
        </span>
        <span className="flex-1" />
        <Segmented<ChangeFilter>
          label="Status"
          value={status}
          onValueChange={(next) => void navigate({ search: { status: next } })}
          options={FILTERS.map((candidate) => ({
            value: candidate.value,
            label: (
              <>
                {candidate.label}
                <span className="text-xs font-normal text-muted-foreground">
                  {all.filter(candidate.match).length}
                </span>
              </>
            ),
          }))}
        />
      </div>

      <div className="flex flex-wrap items-start gap-3">
        <Card aria-label="Review queue" className="min-w-0 flex-[999_1_600px]">
          <CardHeader>
            <CardTitle>
              {filter?.value === "open" ? "Review queue" : `${filter?.label} changes`}
            </CardTitle>
            <CardDescription>oldest first</CardDescription>
            <span className="flex-1" />
            <span className="text-xs text-muted-foreground">
              <Kbd>J</Kbd> <Kbd>K</Kbd> move · <Kbd>↵</Kbd> open task
            </span>
          </CardHeader>
          <div className="overflow-x-auto">
            <div className="min-w-[720px]">
              <div
                className={cn(
                  ROW,
                  "min-h-[30px] border-b border-row px-3.5 text-[11px] font-semibold text-faint",
                )}
              >
                <span />
                <span>CHANGE</span>
                <span>TASK</span>
                <span>AGENT</span>
                <span>RESULT</span>
                <span>BASE</span>
                <span>AGE</span>
              </div>
              {changes.isError ? (
                <Empty>Changes could not be read.</Empty>
              ) : shown.length === 0 ? (
                <Empty>{changes.isPending ? "Loading…" : "Nothing here."}</Empty>
              ) : (
                shown.map((change) => (
                  <button
                    key={change.id}
                    type="button"
                    onClick={() => select(change)}
                    aria-pressed={change.id === selected?.id}
                    className={cn(
                      ROW,
                      "min-h-12 w-full cursor-pointer border-0 border-b border-row bg-transparent px-3.5 text-left font-[inherit] text-[13px] text-foreground hover:bg-hover",
                      change.id === selected?.id &&
                        "bg-selected shadow-[inset_2px_0_0_var(--primary)] hover:bg-selected",
                    )}
                  >
                    <StatusDot
                      tone={changeTone(change.status)}
                      label={changeStatusLabel(change.status)}
                    />
                    <span className="font-mono text-xs text-muted-foreground">
                      {changeLabel(change.id)}
                    </span>
                    <span className="flex min-w-0 flex-col gap-0.5">
                      <span className="truncate">
                        {titles.get(change.task_id) ?? taskLabel(change.task_id)}
                      </span>
                      <span
                        className={cn(
                          "text-[11px] text-muted-foreground",
                          change.status === "stale" && "text-status-stale",
                        )}
                      >
                        {taskLabel(change.task_id)} · {changeStatusLabel(change.status)}
                      </span>
                    </span>
                    <span className="truncate text-soft">{agentName(change.proposed_by)}</span>
                    <span className="truncate font-mono text-xs text-muted-foreground">
                      {change.branch}
                    </span>
                    <span
                      className={cn(
                        "font-mono text-xs text-muted-foreground",
                        change.status === "stale" && "text-status-stale",
                      )}
                    >
                      {shortSha(change.base_sha)}
                    </span>
                    <span className="font-mono text-xs text-faint">
                      {age(change.created_at, now)}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>
          {all.length >= 200 && (
            <p className="m-0 px-3.5 py-2.5 text-[11px] text-faint">
              The listing holds the project's first 200 changes.
            </p>
          )}
        </Card>

        {selected ? (
          <ChangeDetail
            change={selected}
            title={titles.get(selected.task_id)}
            repositoryId={repositories.get(selected.task_id)}
            onReview={{
              approve: canApprove ? () => setReview("approve") : undefined,
              reject: canReject ? () => setReview("reject") : undefined,
            }}
          />
        ) : (
          <Card className="min-w-0 flex-[1_1_400px]">
            <Empty>Select a change.</Empty>
          </Card>
        )}
      </div>

      {selected && (
        <Card aria-label="Diff of the selected change">
          <CardHeader>
            <CardTitle>Diff · {changeLabel(selected.id)}</CardTitle>
            <CardDescription>
              what the change does to its base, as the Git host sees it
            </CardDescription>
          </CardHeader>
          <DiffView changeId={selected.id} />
        </Card>
      )}

      {review && selected && (
        <ReviewChangeDialog
          change={selected}
          verdict={review}
          open
          onOpenChange={(open) => !open && setReview(null)}
        />
      )}
    </div>
  );
}

function ChangeDetail({
  change,
  title,
  repositoryId,
  onReview,
}: {
  change: ChangeResponse;
  title?: string;
  /** The task's repository, to open its code at this change's result. */
  repositoryId?: string;
  /** Each verdict the caller may give on this change; absent when it may not. */
  onReview: { approve?: () => void; reject?: () => void };
}) {
  const { agentName, can } = useWorkspace();
  const history = useResourceLog(change.id, can(LOG_READ));
  return (
    <Card aria-label="Selected change" className="flex min-w-0 flex-[1_1_400px] flex-col">
      <CardHeader>
        <StatusDot tone={changeTone(change.status)} label={changeStatusLabel(change.status)} />
        <CardTitle>
          {changeLabel(change.id)} · {title ?? taskLabel(change.task_id)}
        </CardTitle>
      </CardHeader>
      <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
        <Prop label="Status">{changeStatusLabel(change.status)}</Prop>
        <Prop label="Task" className="text-link">
          <Link to="/tasks/$taskId" params={{ taskId: change.task_id }}>
            {taskLabel(change.task_id)}
          </Link>
        </Prop>
        <Prop label="Agent">
          {agentName(change.proposed_by)} · lease epoch {change.lease_epoch}
        </Prop>
        <Prop label="Runs on">
          {[change.agent_harness, change.agent_model].filter(Boolean).join(" · ") || "not declared"}
        </Prop>
        <Prop label="Base" mono title={change.base_sha}>
          {shortSha(change.base_sha)}
        </Prop>
        <Prop label="Result" mono title={change.result_sha}>
          {change.branch} @ {shortSha(change.result_sha)}
        </Prop>
        {can(CODE_READ) && repositoryId && (
          <Prop label="Code" className="text-link">
            <Link to="/code" search={{ repo: repositoryId, ref: change.result_sha }}>
              Browse the result
            </Link>
          </Prop>
        )}
        <Prop label="Proposed">{dateTime(change.created_at)}</Prop>
      </div>

      {change.status === "stale" ? (
        <div className="mx-3.5 mb-3 rounded-lg border border-border-strong bg-surface px-3 py-2.5 text-xs leading-[18px] text-soft">
          <b className="text-status-stale">Stale.</b> The target moved after this change was
          proposed. Nothing merges on an old base: the agent must rebase and propose again.
        </div>
      ) : changeIsOpen(change) ? (
        <div className="mx-3.5 mb-3 rounded-lg border border-border-strong bg-surface px-3 py-2.5 text-xs leading-[18px] text-soft">
          <b className="text-foreground">Open.</b> The Git host confirmed that {change.branch}{" "}
          points at {shortSha(change.result_sha)} and builds on the task's base. If the target moves
          before integration, the change becomes stale.
        </div>
      ) : null}

      <div className="flex flex-col gap-1.5 border-t border-border px-3.5 py-3">
        <span className="text-[13px] font-semibold">History</span>
        {!can(LOG_READ) ? (
          <span className="text-xs text-muted-foreground">Needs the operator token.</span>
        ) : (history.data ?? []).length === 0 ? (
          <span className="text-xs text-muted-foreground">
            {history.isPending ? "Loading…" : "No history."}
          </span>
        ) : (
          history.data?.slice(0, 12).map((entry) => <HistoryLine key={entry.id} entry={entry} />)
        )}
      </div>

      <div className="border-t border-border">
        <ChangeStanding changeId={change.id} />
      </div>
      <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
        {onReview.approve && (
          <Button size="lg" variant="primary" onClick={onReview.approve}>
            Approve <Kbd>A</Kbd>
          </Button>
        )}
        {onReview.reject && (
          <Button size="lg" variant="danger" onClick={onReview.reject}>
            Reject <Kbd>X</Kbd>
          </Button>
        )}
        <Link
          to="/tasks/$taskId"
          params={{ taskId: change.task_id }}
          search={{ tab: "diff" }}
          className="inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-border-strong bg-surface px-3 text-xs text-foreground hover:bg-surface-2 hover:text-foreground"
        >
          Open task <Kbd>↵</Kbd>
        </Link>
      </div>
    </Card>
  );
}
