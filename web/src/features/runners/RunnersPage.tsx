/**
 * What every runner is doing, now: each live attempt, each host and its
 * slots, and one attempt's output when picked.
 */
import { Link, useSearch } from "@tanstack/react-router";
import { useAgentDrains, useAttemptActivity } from "@/api/attempts";
import { useRunnerHosts } from "@/api/queries";
import { AgentCommandButton } from "@/components/operations/AgentCommandButton";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { age, taskLabel } from "@/domain/format";
import { slotSummary } from "@/domain/placement";
import { AGENT_DRAIN } from "@/gen/ops";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE, ATTEMPT_WATCH } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { AttemptPanel } from "./AttemptPanel";

const ROW =
  "grid grid-cols-[minmax(120px,1fr)_minmax(110px,1fr)_110px_130px_90px_80px] items-center gap-2.5 border-b border-row px-3.5 last:border-b-0";

export function RunnersPage() {
  const { agents, agentName, can, offers } = useWorkspace();
  const { task } = useSearch({ from: "/runners" });
  const now = useNow(1000);
  const watching = can(ATTEMPT_WATCH);
  const { attempts, error } = useAttemptActivity(watching);
  const drains = useAgentDrains(watching);
  const hosts = useRunnerHosts(can(AGENT_MANAGE));
  const draining = new Set(drains.data?.agents ?? []);
  // Idle agents of this project, so they can be drained too.
  const busy = new Set((attempts ?? []).map((attempt) => attempt.agent_id));
  const idle = agents.filter((agent) => !agent.disabled_at && !busy.has(agent.id));
  const command = (id: string) =>
    offers(AGENT_DRAIN) && (
      <span className="flex justify-end">
        <AgentCommandButton agent={id} name={agentName(id)} draining={draining.has(id)} />
      </span>
    );

  if (!watching) {
    return (
      <div className="px-[22px] py-6">
        <Empty>This token may not watch attempts.</Empty>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Runners</h1>

      <Card aria-label="Attempts">
        <CardHeader>
          <CardTitle>Now</CardTitle>
          <CardDescription>
            every agent, as its runner reports it · select a task to watch it
            {error && ` · ${error}`}
          </CardDescription>
        </CardHeader>
        <div className="overflow-x-auto text-[13px]">
          <div className="min-w-[720px]">
            <div className={cn(ROW, "min-h-[30px] text-[11px] font-semibold text-faint")}>
              <span>AGENT</span>
              <span>TASK</span>
              <span>PHASE</span>
              <span>TOKENS IN / OUT</span>
              <span>LAST OUTPUT</span>
              <span />
            </div>
            {attempts === null && <Empty>Connecting…</Empty>}
            {attempts?.map((attempt) => (
              <div
                key={`${attempt.task_id}:${attempt.lease_epoch}`}
                className={cn(ROW, "min-h-10")}
              >
                <span className="truncate">{agentName(attempt.agent_id)}</span>
                <Link
                  to="/runners"
                  search={{ task: attempt.task_id }}
                  className="truncate font-mono text-xs"
                >
                  {taskLabel(attempt.task_id)} e{attempt.lease_epoch}
                </Link>
                <span className="text-xs">
                  {attempt.phase}
                  {attempt.round > 0 && ` · round ${attempt.round + 1}`}
                </span>
                <span className="font-mono text-xs text-muted-foreground">
                  {attempt.input_tokens} / {attempt.output_tokens}
                </span>
                <span className="font-mono text-xs text-faint">
                  {attempt.last_output_at ? age(attempt.last_output_at, now) : "—"}
                </span>
                {command(attempt.agent_id)}
              </div>
            ))}
            {attempts !== null &&
              idle.map((agent) => (
                <div key={agent.id} className={cn(ROW, "min-h-10 text-muted-foreground")}>
                  <span className="truncate">{agent.name}</span>
                  <span>—</span>
                  <span className="text-xs">{draining.has(agent.id) ? "draining" : "idle"}</span>
                  <span />
                  <span />
                  {command(agent.id)}
                </div>
              ))}
          </div>
        </div>
      </Card>

      {task && <AttemptPanel key={task} task={task} />}

      {can(AGENT_MANAGE) && (
        <Card aria-label="Hosts">
          <CardHeader>
            <CardTitle>Hosts</CardTitle>
            <CardDescription>online while they report, every 30 seconds</CardDescription>
          </CardHeader>
          {(hosts.data?.hosts ?? []).map((host) => (
            <div
              key={host.id}
              className="flex min-h-10 flex-wrap items-center gap-3 border-b border-row px-3.5 text-[13px] last:border-b-0"
            >
              <span className="min-w-40 truncate">{host.name}</span>
              <span className={cn("text-xs", !host.availability && "text-status-stale")}>
                {host.availability ? "online" : "offline"}
              </span>
              <span className="text-xs">{slotSummary(host.availability)}</span>
              <span className="font-mono text-xs text-muted-foreground">
                {Object.entries(host.availability?.load ?? {})
                  .map(([name, value]) => `${name} ${value}`)
                  .join(" · ")}
              </span>
            </div>
          ))}
        </Card>
      )}
    </div>
  );
}
