import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { Copy } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError } from "@/api/client";
import { useResourceLog, useTask, useTaskChanges } from "@/api/queries";
import { ChangeStanding } from "@/components/ChangeStanding";
import { DiffView } from "@/components/DiffView";
import { HistoryLine } from "@/components/LogEntry";
import { DeleteTaskDialog } from "@/components/operations/DeleteTaskDialog";
import { EditTaskDialog } from "@/components/operations/EditTaskDialog";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { RequeueTaskDialog } from "@/components/operations/RequeueTaskDialog";
import { TagEditor } from "@/components/operations/TagEditor";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import { Planned } from "@/components/ui/planned";
import { Prop } from "@/components/ui/prop";
import { StatusDot } from "@/components/ui/status-dot";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { attemptReason } from "@/domain/attempts";
import { age, changeLabel, countdown, dateTime, shortSha, taskLabel } from "@/domain/format";
import { costTerms, costTotal, minutes, requirementName } from "@/domain/placement";
import {
  changeStatusLabel,
  changeTone,
  leaseIsLive,
  leaseIsStuck,
  taskIsRequeueable,
  taskStatusLabel,
  taskTone,
} from "@/domain/status";
import { TASK_DELETE, TASK_RELEASE, TASK_REQUEUE, TASK_UPDATE } from "@/gen/ops";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useNow } from "@/hooks/use-now";
import { copy } from "@/lib/clipboard";
import { LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { LeaseTimeline } from "./LeaseTimeline";
import type { TaskTab } from "./search-params";
import { TaskInsights } from "./TaskInsights";

export function TaskPage() {
  const { taskId } = useParams({ from: "/tasks/$taskId" });
  const { tab = "changes" } = useSearch({ from: "/tasks/$taskId" });
  const navigate = useNavigate({ from: "/tasks/$taskId" });
  const { agentName, offers, can, project } = useWorkspace();
  const now = useNow(1000);
  const task = useTask(taskId);
  const changes = useTaskChanges(taskId);
  const history = useResourceLog(taskId, can(LOG_READ));
  const [dialog, setDialog] = useState<"edit" | "release" | "requeue" | "delete" | null>(null);

  const detail = task.data;
  const lease = detail?.lease ?? null;
  const live = detail ? leaseIsLive(detail.status, lease, now) : false;
  const stuck = detail ? leaseIsStuck(detail.status, lease, now) : false;
  const canRelease = offers(TASK_RELEASE) && (live || stuck);
  const canRequeue =
    offers(TASK_REQUEUE) && detail !== undefined && taskIsRequeueable(detail.status);
  const setTab = (next: string) =>
    void navigate({ search: { tab: next as TaskTab }, replace: true });

  useHotkeys({
    "1": () => setTab("changes"),
    "2": () => setTab("history"),
    "3": () => setTab("diff"),
    "4": () => setTab("insights"),
    "5": () => setTab("logs"),
    r: () => {
      if (canRelease) setDialog("release");
    },
    e: () => {
      if (canRequeue) setDialog("requeue");
    },
  });

  if (task.isError) {
    const missing = task.error instanceof ApiError && task.error.code === "NOT_FOUND";
    return (
      <div className="px-[22px] py-6">
        <Empty>
          {missing ? "This task does not exist, or it was deleted." : "The task could not be read."}{" "}
          <Link to="/tasks">Back to tasks</Link>
        </Empty>
      </div>
    );
  }
  if (!detail) return <Empty className="py-12">Loading the task…</Empty>;

  const changeList = changes.data?.changes ?? [];
  const latest = changeList.at(-1);
  const tone = taskTone({ ...detail, lease }, now);

  return (
    <Tabs value={tab} onValueChange={setTab} className="flex min-w-0 flex-col">
      <header className="flex flex-col gap-2 border-b border-border px-[22px] pt-3.5">
        <div className="flex flex-wrap items-center gap-2.5">
          <StatusDot tone={tone} label={taskStatusLabel(detail.status)} />
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">{detail.title}</h1>
          <button
            type="button"
            className="inline-flex cursor-pointer items-center gap-1 border-0 bg-transparent p-0 font-mono text-xs text-muted-foreground hover:text-foreground"
            title="Copy the task ID"
            onClick={() => void copy(detail.id).then((ok) => ok && toast.success("Task ID copied"))}
          >
            {taskLabel(detail.id)} <Copy className="size-3" aria-hidden />
          </button>
          <span className="flex-1" />
          {detail.external_link?.url && (
            <Button asChild>
              <a href={detail.external_link.url} target="_blank" rel="noreferrer noopener">
                Open {detail.external_link.external_id}
              </a>
            </Button>
          )}
          {offers(TASK_UPDATE) && <Button onClick={() => setDialog("edit")}>Edit</Button>}
          {canRelease && (
            <Button onClick={() => setDialog("release")}>
              Release lease <Kbd>R</Kbd>
            </Button>
          )}
          {canRequeue && (
            <Button onClick={() => setDialog("requeue")}>
              Requeue <Kbd>E</Kbd>
            </Button>
          )}
          {offers(TASK_DELETE) && (
            <Button variant="danger" onClick={() => setDialog("delete")}>
              Delete task
            </Button>
          )}
        </div>
        <TabsList aria-label="Task sections">
          <TabsTrigger value="changes">
            Changes <span className="text-xs text-muted-foreground">{changeList.length}</span>
          </TabsTrigger>
          <TabsTrigger value="history">
            History <Kbd>2</Kbd>
          </TabsTrigger>
          <TabsTrigger value="diff">
            Diff <Kbd>3</Kbd>
          </TabsTrigger>
          <TabsTrigger value="insights">
            Insights <Kbd>4</Kbd>
          </TabsTrigger>
          <TabsTrigger value="logs">
            Agent log <Kbd>5</Kbd>
          </TabsTrigger>
        </TabsList>
      </header>

      <div className="flex flex-wrap items-start gap-3 px-[22px] pt-3.5 pb-6">
        <div className="flex min-w-0 flex-[999_1_560px] flex-col gap-3">
          <Card aria-label="Description">
            <CardHeader>
              <CardTitle>Description</CardTitle>
              <CardDescription>what the agent reads with the task</CardDescription>
            </CardHeader>
            {detail.description.trim() === "" ? (
              <Empty>Only the title says what to do.</Empty>
            ) : (
              <p className="m-0 max-h-80 overflow-y-auto whitespace-pre-wrap break-words px-3.5 py-3 text-[13px] leading-5 text-soft">
                {detail.description}
              </p>
            )}
          </Card>
          <TabsContent value="changes">
            <Card aria-label="Changes of this task">
              <CardHeader>
                <CardTitle>Changes</CardTitle>
                <CardDescription>
                  oldest first, stale and rejected included, with why each stopped
                </CardDescription>
              </CardHeader>
              {changeList.length === 0 ? (
                <Empty>No change proposed yet.</Empty>
              ) : (
                changeList.map((change) => {
                  const attempt = detail.history.find((entry) => entry.change_id === change.id);
                  const reason = attempt ? attemptReason(attempt) : null;
                  return (
                    <Link
                      key={change.id}
                      to="/changes"
                      search={{ change: change.id, status: "all" }}
                      className="grid grid-cols-[18px_84px_1fr_auto_auto] items-center gap-2.5 border-b border-row px-3.5 py-2.5 text-[13px] text-foreground last:border-b-0 hover:bg-hover hover:text-foreground"
                    >
                      <StatusDot
                        tone={changeTone(change.status)}
                        label={changeStatusLabel(change.status)}
                      />
                      <span className="font-mono text-xs text-muted-foreground">
                        {changeLabel(change.id)}
                      </span>
                      <span className="flex min-w-0 flex-col">
                        <span className="truncate font-mono text-xs">
                          {change.branch} @ {shortSha(change.result_sha)}
                        </span>
                        <span className="text-[11px] text-muted-foreground">
                          {agentName(change.proposed_by)} · epoch {change.lease_epoch}
                          {change.agent_model && ` · ${change.agent_model}`}
                        </span>
                        {reason && (
                          <span className="truncate text-[11px] text-status-stale" title={reason}>
                            {reason}
                          </span>
                        )}
                      </span>
                      <span className="text-xs text-muted-foreground">
                        {changeStatusLabel(change.status)}
                      </span>
                      <span className="font-mono text-xs text-faint">
                        {age(change.created_at, now)}
                      </span>
                    </Link>
                  );
                })
              )}
            </Card>
          </TabsContent>
          <TabsContent value="history">
            <Card aria-label="History">
              <CardHeader>
                <CardTitle>History</CardTitle>
                <CardDescription>
                  every write to the task, its lease, tags, and changes
                </CardDescription>
              </CardHeader>
              {!can(LOG_READ) ? (
                <Empty>Reading the change log needs the operator token.</Empty>
              ) : history.isPending ? (
                <Empty>Loading…</Empty>
              ) : (history.data ?? []).length === 0 ? (
                <Empty>No history recorded.</Empty>
              ) : (
                <div className="flex flex-col gap-2.5 px-3.5 py-3">
                  {history.data?.map((entry) => (
                    <HistoryLine key={entry.id} entry={entry} />
                  ))}
                </div>
              )}
            </Card>
          </TabsContent>
          <TabsContent value="diff">
            <Card aria-label="Diff of the latest change">
              <CardHeader>
                <CardTitle>Diff</CardTitle>
                <CardDescription>
                  {latest
                    ? `the latest change, ${changeLabel(latest.id)} on ${latest.branch}`
                    : "the latest change"}
                </CardDescription>
              </CardHeader>
              {latest ? <DiffView changeId={latest.id} /> : <Empty>No change proposed yet.</Empty>}
            </Card>
          </TabsContent>
          <TabsContent value="insights">
            <TaskInsights
              taskId={detail.id}
              projectId={detail.project_id}
              createdAt={detail.created_at}
              now={now}
            />
          </TabsContent>
          <TabsContent value="logs">
            <Planned title="Agent log">
              Runs do not stream their logs to Magentos yet; agents report through MCP calls, which
              show in History.
            </Planned>
          </TabsContent>
        </div>

        <aside className="flex min-w-0 flex-[1_1_320px] flex-col gap-3">
          <Card aria-label="Properties">
            <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
              <Prop label="Status" className="text-status-proposed">
                {stuck ? "Claimed · lease expired" : taskStatusLabel(detail.status)}
              </Prop>
              <Prop label="Priority" mono>
                {detail.priority}
              </Prop>
              <Prop label="Holder">
                {lease ? (
                  <>
                    {agentName(lease.holder_id)}
                    {(lease.holder_harness || lease.holder_model) && (
                      <span className="text-muted-foreground">
                        {" "}
                        ({[lease.holder_harness, lease.holder_model].filter(Boolean).join(" · ")})
                      </span>
                    )}
                    {!live && !stuck && (
                      <span className="text-muted-foreground"> · last holder</span>
                    )}
                  </>
                ) : (
                  "never claimed"
                )}
              </Prop>
              <Prop
                label="Lease"
                mono
                className={live ? "text-status-claimed" : stuck ? "text-status-stale" : ""}
              >
                {lease
                  ? `epoch ${lease.epoch} · ${live ? `${countdown(lease.expires_at, now)} left` : `ended ${age(lease.expires_at, now)} ago`}`
                  : "—"}
              </Prop>
              <Prop label="Base" mono title={detail.base_sha}>
                {detail.repository.default_ref.replace("refs/heads/", "")} @{" "}
                {shortSha(detail.base_sha)}
              </Prop>
              <Prop label="Result" mono>
                {latest ? `${latest.branch} @ ${shortSha(latest.result_sha)}` : "—"}
              </Prop>
              <Prop label="Repository" title={detail.repository.git_remote_url}>
                {detail.repository.git_remote_url.replace(/^https?:\/\//, "")}
              </Prop>
              <Prop label="Project">{project?.name ?? detail.project_id}</Prop>
              <Prop label="Tracker">
                {detail.external_link ? (
                  detail.external_link.url ? (
                    <a href={detail.external_link.url} target="_blank" rel="noreferrer noopener">
                      {detail.external_link.provider} {detail.external_link.external_id}
                    </a>
                  ) : (
                    `${detail.external_link.provider} ${detail.external_link.external_id}`
                  )
                ) : (
                  "—"
                )}
              </Prop>
              <Prop label="Created">{dateTime(detail.created_at)}</Prop>
              <div className="grid min-h-7 grid-cols-[104px_1fr] items-start gap-2 py-1 text-xs">
                <span className="pt-0.5 text-muted-foreground">Tags</span>
                <TagEditor resource="task" id={detail.id} />
              </div>
            </div>
          </Card>

          <Card aria-label="Placement">
            <CardHeader>
              <CardTitle>Placement</CardTitle>
              <CardDescription>
                what it needs, and the slot the planner holds it for
              </CardDescription>
            </CardHeader>
            <div className="flex flex-col gap-0.5 px-3.5 pb-2.5">
              <Prop label="Requires">
                {Object.keys(detail.requirements).length === 0
                  ? "any agent"
                  : Object.entries(detail.requirements)
                      .map(([key, value]) =>
                        value ? `${requirementName(key)} ${value}` : requirementName(key),
                      )
                      .join(" · ")}
              </Prop>
              <Prop label="Reserved for">
                {detail.reservation
                  ? `${agentName(detail.reservation.agent_id)} · ${countdown(detail.reservation.expires_at, now)} left`
                  : "no one: the first eligible agent takes it"}
              </Prop>
              {detail.reservation && (
                <Prop label="Cost">
                  {minutes(costTotal(detail.reservation.cost))}
                  {costTerms(detail.reservation.cost).length > 0 &&
                    ` (${costTerms(detail.reservation.cost).join(", ")})`}
                  {` · policy v${detail.reservation.policy_version}`}
                </Prop>
              )}
            </div>
          </Card>

          <Card aria-label="Lease timeline">
            <CardHeader>
              <CardTitle>Lease timeline</CardTitle>
              <CardDescription>cap {project?.max_lease_seconds ?? 300} s per lease</CardDescription>
            </CardHeader>
            {can(LOG_READ) ? (
              <LeaseTimeline
                entries={history.data ?? []}
                lease={lease}
                changes={changeList}
                now={now}
              />
            ) : (
              <Empty>
                The timeline is read from the change log, which needs the operator token.
              </Empty>
            )}
          </Card>

          <Card aria-label="Evidence">
            <CardHeader>
              <CardTitle>Evidence</CardTitle>
              <CardDescription>
                {latest
                  ? `checks and verdicts of ${changeLabel(latest.id)}`
                  : "checks and verdicts"}
              </CardDescription>
            </CardHeader>
            {latest ? (
              <ChangeStanding changeId={latest.id} />
            ) : (
              <Empty>No change proposed yet.</Empty>
            )}
          </Card>
        </aside>
      </div>

      {dialog === "edit" && (
        <EditTaskDialog task={detail} open onOpenChange={(open) => !open && setDialog(null)} />
      )}
      {dialog === "release" && (
        <ReleaseLeaseDialog task={detail} open onOpenChange={(open) => !open && setDialog(null)} />
      )}
      {dialog === "requeue" && (
        <RequeueTaskDialog task={detail} open onOpenChange={(open) => !open && setDialog(null)} />
      )}
      {dialog === "delete" && (
        <DeleteTaskDialog task={detail} open onOpenChange={(open) => !open && setDialog(null)} />
      )}
    </Tabs>
  );
}
