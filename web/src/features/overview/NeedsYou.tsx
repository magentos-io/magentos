import { Link } from "@tanstack/react-router";
import { useMemo, useState } from "react";
import { toast } from "sonner";
import { stopWaiting, useWaiting, waitForLease } from "@/api/waiting";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { RequeueTaskDialog } from "@/components/operations/RequeueTaskDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { type Need, type NeedKind, needsYou } from "@/domain/attention";
import { age, clock, countdown } from "@/domain/format";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import { TASK_RELEASE, TASK_REQUEUE } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

/** Rows shown before the rest are summed up. */
const MOST = 8;

const LABEL: Record<NeedKind, { text: string; tone: string }> = {
  stuck: { text: "stuck", tone: "text-destructive border-destructive-border" },
  silent: { text: "silent", tone: "text-status-validating border-status-validating" },
  approve: { text: "approve", tone: "text-status-done border-status-done" },
  failed: { text: "failed", tone: "text-destructive border-destructive-border" },
  blocked: { text: "blocked", tone: "text-status-validating border-status-validating" },
  review: { text: "review", tone: "text-muted-foreground border-border-strong" },
};

/**
 * Everything that waits on the operator, most urgent first: leases whose
 * holder stopped, changes ready to approve, tasks that failed or are blocked.
 * Each row offers what the operations catalog allows for it.
 */
export function NeedsYou({ tasks, changes }: { tasks: TaskListItem[]; changes: ChangeResponse[] }) {
  const { agentName, offers } = useWorkspace();
  // Silence is a matter of seconds, so this ticks faster than the page.
  const now = useNow(5000);
  const waiting = useWaiting(now);
  const needs = useMemo(
    () => needsYou(tasks, changes, now, waiting),
    [tasks, changes, now, waiting],
  );
  const [releasing, setReleasing] = useState<TaskListItem | null>(null);
  const [requeuing, setRequeuing] = useState<TaskListItem | null>(null);

  const wait = (need: Need) => {
    if (!need.lease) return;
    const { epoch, expires_at } = need.lease;
    waitForLease(need.taskId, epoch, Date.parse(expires_at));
    toast.success("Waiting for the lease to lapse", {
      description: `It lapses at ${clock(expires_at)}, then any agent may claim the task. This choice stays in this browser.`,
      action: { label: "Undo", onClick: () => stopWaiting(need.taskId, epoch) },
    });
  };

  const detail = (need: Need): string => {
    const holder = need.lease ? agentName(need.lease.holder_id) : null;
    const since = age(new Date(need.since), now);
    switch (need.kind) {
      case "stuck":
        return `${holder} · lease expired ${since} ago`;
      case "silent":
        return `${holder} · should have renewed ${since} ago · lapses in ${countdown(need.lease?.expires_at ?? new Date(now), now)}`;
      case "approve":
        return `checks passed · waiting for you · proposed ${since} ago`;
      case "review":
        return `${need.changeStatus} · proposed ${since} ago`;
      case "failed":
        return `${need.task?.attempts ?? "?"}/${need.task?.max_attempts ?? "?"} attempts used`;
      case "blocked":
        return "waits on something outside the agents' reach";
    }
  };

  const shown = needs.slice(0, MOST);

  return (
    <Card aria-label="Needs you">
      <CardHeader>
        <CardTitle>Needs you</CardTitle>
        <span className="text-xs text-muted-foreground">{needs.length}</span>
        <CardDescription>most urgent first</CardDescription>
      </CardHeader>
      {shown.length === 0 ? (
        <Empty>Nothing waits on you.</Empty>
      ) : (
        <ul className="m-0 flex list-none flex-col p-0">
          {shown.map((need) => (
            <li
              key={`${need.kind}-${need.changeId ?? need.taskId}`}
              className="grid grid-cols-[64px_minmax(0,1fr)_auto] items-center gap-2.5 border-b border-row px-3.5 py-2 text-[13px] last:border-b-0"
            >
              <span
                className={cn(
                  "rounded-full border px-2 text-center text-[11px] leading-5",
                  LABEL[need.kind].tone,
                )}
              >
                {LABEL[need.kind].text}
              </span>
              <span className="flex min-w-0 flex-col">
                <Link
                  to="/tasks/$taskId"
                  params={{ taskId: need.taskId }}
                  className="truncate text-[#e4e4e7] hover:text-[#e4e4e7]"
                >
                  {need.title}
                </Link>
                <span className="truncate text-[11px] text-muted-foreground">{detail(need)}</span>
              </span>
              <span className="flex flex-wrap justify-end gap-1.5">
                {(need.kind === "stuck" || need.kind === "silent") &&
                  need.task &&
                  offers(TASK_RELEASE) && (
                    <Button size="sm" onClick={() => setReleasing(need.task)}>
                      Release
                    </Button>
                  )}
                {need.kind === "silent" && (
                  <Button size="sm" onClick={() => wait(need)}>
                    Wait
                  </Button>
                )}
                {(need.kind === "failed" || need.kind === "blocked") &&
                  need.task &&
                  offers(TASK_REQUEUE) && (
                    <Button size="sm" onClick={() => setRequeuing(need.task)}>
                      Requeue
                    </Button>
                  )}
                {need.changeId && (
                  <Button asChild size="sm">
                    <Link to="/changes" search={{ change: need.changeId, status: "open" }}>
                      {need.kind === "approve" ? "Approve…" : "Review"}
                    </Link>
                  </Button>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
      {needs.length > shown.length && (
        <p className="m-0 px-3.5 py-2.5 text-[11px] text-faint">
          and {needs.length - shown.length} more, less urgent
        </p>
      )}

      {releasing && (
        <ReleaseLeaseDialog
          task={releasing}
          open
          onOpenChange={(open) => !open && setReleasing(null)}
        />
      )}
      {requeuing && (
        <RequeueTaskDialog
          task={requeuing}
          open
          onOpenChange={(open) => !open && setRequeuing(null)}
        />
      )}
    </Card>
  );
}
