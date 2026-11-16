import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useChanges, useTasks } from "@/api/queries";
import { DisableAgentDialog } from "@/components/operations/DisableAgentDialog";
import { EnrollAgentDialog } from "@/components/operations/EnrollAgentDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { StatusDot } from "@/components/ui/status-dot";
import { ACTIVITY_LABEL, ACTIVITY_TONE, type Activity, activityOf, heldBy } from "@/domain/agents";
import { age, changeLabel, countdown, taskLabel } from "@/domain/format";
import { changeIsOpen } from "@/domain/status";
import type { AgentResponse } from "@/gen/AgentResponse";
import { AGENT_DISABLE } from "@/gen/ops";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const ROW =
  "grid grid-cols-[18px_minmax(120px,1fr)_minmax(120px,180px)_120px_minmax(160px,1.2fr)_72px_88px] items-center gap-2.5";

export function AgentsPage() {
  const { agents, can, offers, project, projectId } = useWorkspace();
  const now = useNow(5000);
  const tasks = useTasks(projectId);
  const changes = useChanges(projectId);
  const [disabling, setDisabling] = useState<AgentResponse | null>(null);
  const [enrolling, setEnrolling] = useState(false);

  const taskList = tasks.data?.tasks ?? [];
  const open = (changes.data?.changes ?? []).filter(changeIsOpen);
  // Agents that can still work come first; disabled ones close the list.
  const rows = agents
    .map((agent) => ({ agent, activity: activityOf(agent, taskList, open, now) }))
    .sort(
      (a, b) => Number(a.activity.kind === "disabled") - Number(b.activity.kind === "disabled"),
    );
  const working = rows.filter((row) => row.activity.kind === "working").length;

  if (!can(AGENT_MANAGE)) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Listing the agents needs the operator token.</Empty>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Agents</h1>
        <span className="text-xs text-muted-foreground">
          {project?.name ?? "project"} · {agents.length} agent{agents.length === 1 ? "" : "s"} ·{" "}
          {working} working
        </span>
        <span className="flex-1" />
        {projectId && <Button onClick={() => setEnrolling(true)}>Enroll agent</Button>}
      </div>

      <Card aria-label="Agents">
        <CardHeader>
          <CardTitle>Agents</CardTitle>
          <CardDescription>
            what each is doing, read from the leases and changes of the project's tasks
          </CardDescription>
        </CardHeader>
        <div className="overflow-x-auto">
          <div className="min-w-[760px]">
            <div
              className={cn(
                ROW,
                "min-h-[30px] border-b border-row px-3.5 text-[11px] font-semibold text-faint",
              )}
            >
              <span />
              <span>AGENT</span>
              <span>RUNS ON</span>
              <span>STATE</span>
              <span>HOLDS</span>
              <span>SINCE</span>
              <span />
            </div>
            {agents.length === 0 ? (
              <Empty>No agent has registered in this project yet.</Empty>
            ) : (
              rows.map(({ agent, activity }) => (
                <div
                  key={agent.id}
                  className={cn(
                    ROW,
                    "min-h-12 border-b border-row px-3.5 text-[13px] last:border-b-0",
                    activity.kind === "disabled" && "opacity-60",
                  )}
                >
                  <StatusDot
                    tone={ACTIVITY_TONE[activity.kind]}
                    label={ACTIVITY_LABEL[activity.kind]}
                  />
                  <span className="truncate text-[#e4e4e7]" title={agent.id}>
                    {agent.name}
                  </span>
                  <span className="truncate text-xs text-muted-foreground">
                    {[agent.harness, agent.model].filter(Boolean).join(" · ") || "not declared"}
                  </span>
                  <span
                    className={cn(
                      "text-xs",
                      activity.kind === "silent" || activity.kind === "lapsed"
                        ? "text-status-stale"
                        : "text-soft",
                    )}
                  >
                    {ACTIVITY_LABEL[activity.kind]}
                  </span>
                  <Holds activity={activity} now={now} />
                  <span className="font-mono text-xs text-faint">
                    {age(agent.disabled_at ?? agent.created_at, now)}
                  </span>
                  <span className="flex justify-end">
                    {activity.kind !== "disabled" && offers(AGENT_DISABLE) && (
                      <Button variant="danger" size="sm" onClick={() => setDisabling(agent)}>
                        Disable
                      </Button>
                    )}
                  </span>
                </div>
              ))
            )}
          </div>
        </div>
      </Card>

      {enrolling && projectId && (
        <EnrollAgentDialog projectId={projectId} agents={agents} open onOpenChange={setEnrolling} />
      )}
      {disabling &&
        (() => {
          const held = heldBy(disabling, taskList);
          return (
            <DisableAgentDialog
              agent={disabling}
              holding={held ? { id: held.id, title: held.title } : null}
              open
              onOpenChange={(open) => !open && setDisabling(null)}
            />
          );
        })()}
    </div>
  );
}

/** The task the agent holds, or the change it waits on. */
function Holds({ activity, now }: { activity: Activity; now: number }) {
  if (activity.kind === "working" || activity.kind === "silent" || activity.kind === "lapsed") {
    const { task } = activity;
    return (
      <span className="flex min-w-0 flex-col">
        <Link
          to="/tasks/$taskId"
          params={{ taskId: task.id }}
          className="truncate text-[#e4e4e7] hover:text-[#e4e4e7]"
        >
          {task.title}
        </Link>
        <span className="font-mono text-[11px] text-muted-foreground">
          {taskLabel(task.id)} · epoch {task.lease?.epoch}
          {task.lease &&
            (activity.kind === "lapsed"
              ? ` · expired ${age(task.lease.expires_at, now)} ago`
              : ` · ${countdown(task.lease.expires_at, now)} left`)}
        </span>
      </span>
    );
  }
  if (activity.kind === "waiting") {
    return (
      <Link
        to="/changes"
        search={{ change: activity.change.id, status: "open" }}
        className="truncate font-mono text-xs"
      >
        {changeLabel(activity.change.id)} · {activity.change.status}
      </Link>
    );
  }
  return <span className="text-muted-foreground">—</span>;
}
