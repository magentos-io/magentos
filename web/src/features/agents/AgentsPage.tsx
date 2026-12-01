import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useChanges, usePlacementPolicy, useRunnerHosts, useTasks } from "@/api/queries";
import { DisableAgentDialog } from "@/components/operations/DisableAgentDialog";
import { EnrollAgentDialog } from "@/components/operations/EnrollAgentDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { StatusDot } from "@/components/ui/status-dot";
import { ACTIVITY_LABEL, ACTIVITY_TONE, type Activity, activityOf, heldBy } from "@/domain/agents";
import { age, changeLabel, countdown, taskLabel } from "@/domain/format";
import { offerSummary, slotSummary } from "@/domain/placement";
import { changeIsOpen } from "@/domain/status";
import type { AgentResponse } from "@/gen/AgentResponse";
import { AGENT_DISABLE } from "@/gen/ops";
import type { RunnerHostResponse } from "@/gen/RunnerHostResponse";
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
  const hosts = useRunnerHosts(can(AGENT_MANAGE));
  const policy = usePlacementPolicy(projectId, can(AGENT_MANAGE));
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

      <Card aria-label="Runner hosts">
        <CardHeader>
          <CardTitle>Runner hosts</CardTitle>
          <CardDescription>
            the machines this project's agents run on, as they report themselves
            {policy.data &&
              ` · placement: ${policy.data.policy.strategy}${
                policy.data.version > 0 ? ` (policy v${policy.data.version})` : " (defaults)"
              }, ${policy.data.policy.rules.length} rule${
                policy.data.policy.rules.length === 1 ? "" : "s"
              }`}
          </CardDescription>
        </CardHeader>
        <RunnerHosts
          hosts={(hosts.data?.hosts ?? []).filter((host) =>
            host.agents.some((id) => agents.some((agent) => agent.id === id)),
          )}
          pending={hosts.isPending}
          now={now}
        />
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

const HOST_ROW =
  "grid grid-cols-[minmax(120px,1fr)_minmax(140px,1fr)_120px_minmax(140px,1fr)_72px] items-center gap-2.5";

/** Each host's capacity, what its slots are doing, and what it accepts. */
function RunnerHosts({
  hosts,
  pending,
  now,
}: {
  hosts: RunnerHostResponse[];
  pending: boolean;
  now: number;
}) {
  if (pending) return <Empty>Loading the runner hosts…</Empty>;
  if (hosts.length === 0) {
    return <Empty>No agent of this project has registered a runner host yet.</Empty>;
  }
  return (
    <div className="overflow-x-auto">
      <div className="min-w-[640px]">
        <div
          className={cn(
            HOST_ROW,
            "min-h-[30px] border-b border-row px-3.5 text-[11px] font-semibold text-faint",
          )}
        >
          <span>HOST</span>
          <span>CAPACITY</span>
          <span>SLOTS</span>
          <span>ACCEPTS</span>
          <span>REPORTED</span>
        </div>
        {hosts.map((host) => (
          <div
            key={host.id}
            className={cn(
              HOST_ROW,
              "min-h-10 border-b border-row px-3.5 text-[13px] last:border-b-0",
            )}
          >
            <span className="truncate text-[#e4e4e7]" title={host.id}>
              {host.name}
            </span>
            <span className="truncate font-mono text-xs text-muted-foreground">
              {Object.entries(host.capacity)
                .map(([name, amount]) => `${name} ${amount}`)
                .join(" · ") || "—"}
            </span>
            <span className={cn("text-xs", host.availability ? "text-soft" : "text-status-stale")}>
              {slotSummary(host.availability)}
            </span>
            <span className="truncate text-xs text-muted-foreground">
              {offerSummary(host.offer)}
            </span>
            <span className="font-mono text-xs text-faint">
              {age(host.availability?.reported_at ?? host.reported_at, now)}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
