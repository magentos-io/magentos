import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useMemo } from "react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { useLive } from "@/api/live";
import { useActivity, useChanges, useRepositories, useTasks } from "@/api/queries";
import { TaskTable, TaskTableHints } from "@/components/TaskTable";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { axis, ChartTooltipContent, grid, Legend, Sparkline } from "@/components/ui/chart";
import { Empty } from "@/components/ui/empty";
import { Segmented } from "@/components/ui/segmented";
import { countBy, RANGES, type Range, since } from "@/domain/buckets";
import { ACTOR_COLORS, describeCommit } from "@/domain/describe";
import { age, clock, day } from "@/domain/format";
import { changeIsOpen, leaseIsLive, leaseIsStuck } from "@/domain/status";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import { useNow } from "@/hooks/use-now";
import { LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { NeedsYou } from "./NeedsYou";

const OUTCOMES = ["integrated", "stale", "rejected", "open"] as const;
type Outcome = (typeof OUTCOMES)[number];
const OUTCOME_COLORS: Record<Outcome, string> = {
  integrated: "var(--chart-1)",
  stale: "var(--chart-2)",
  rejected: "var(--chart-3)",
  open: "var(--chart-4)",
};

export function OverviewPage() {
  const { range = "14d" } = useSearch({ from: "/" });
  const navigate = useNavigate({ from: "/" });
  const workspace = useWorkspace();
  const now = useNow(30_000);
  const tasks = useTasks(workspace.projectId);
  const changes = useChanges(workspace.projectId);
  const repositories = useRepositories(workspace.projectId);
  const from = since(range, now);
  const canReadLog = workspace.can(LOG_READ);
  const claims = useActivity(workspace.projectId, "tasks.claim", from, canReadLog);
  const proposals = useActivity(workspace.projectId, "changes.propose", from, canReadLog);

  const taskList = tasks.data?.tasks ?? [];
  const changeList = changes.data?.changes ?? [];
  const taskIds = useMemo(() => new Set(taskList.map((task) => task.id)), [taskList]);

  const live = taskList.filter((task) => leaseIsLive(task.status, task.lease, now));
  const stuck = taskList.filter((task) => leaseIsStuck(task.status, task.lease, now));
  const open = changeList.filter(changeIsOpen);
  const oldestOpen = open[0];
  const inRange = changeList.filter((change) => Date.parse(change.created_at) >= Date.parse(from));
  const staleInRange = inRange.filter((change) => change.status === "stale");
  const holders = new Set(live.map((task) => task.lease?.holder_id));

  const outcomes = countBy(
    inRange,
    (change) => change.created_at,
    (change): Outcome =>
      change.status === "integrated" || change.status === "stale" || change.status === "rejected"
        ? change.status
        : "open",
    OUTCOMES,
    range,
    now,
  );

  // One claim or proposal is one transaction, which writes several rows; the
  // log is not filtered by project, so keep the project's tasks only.
  const transactions = (entries: ChangeLogEntry[] | undefined) => {
    const seen = new Map<number, ChangeLogEntry>();
    for (const entry of entries ?? []) {
      if (entry.resources.some((id) => taskIds.has(id))) seen.set(entry.transaction_id, entry);
    }
    return [...seen.values()];
  };
  const claimTx = transactions(claims.data?.entries);
  const proposalTx = transactions(proposals.data?.entries);
  const throughput = countBy(
    [
      ...claimTx.map((entry) => ({ at: entry.occurred_at, kind: "claims" as const })),
      ...proposalTx.map((entry) => ({ at: entry.occurred_at, kind: "proposals" as const })),
    ],
    (item) => item.at,
    (item) => item.kind,
    ["claims", "proposals"] as const,
    range,
    now,
  );
  const truncated = claims.data?.truncated || proposals.data?.truncated;
  const bucketLabel = (start: number) =>
    range === "24h" ? `${new Date(start).getHours()}:00` : day(new Date(start));

  const kpis = [
    {
      label: "Active leases",
      value: String(live.length),
      note: `${holders.size} agent${holders.size === 1 ? "" : "s"} holding`,
      tone: "text-muted-foreground",
      spark: throughput.map((row) => row.claims),
    },
    {
      label: "Stuck leases",
      value: String(stuck.length),
      note: stuck.length ? "expired while claimed · release or wait" : "none · ok",
      tone: stuck.length ? "text-status-stale" : "text-status-done",
    },
    {
      label: "Awaiting review",
      value: String(open.length),
      note: oldestOpen ? `oldest ${age(oldestOpen.created_at, now)}` : "queue empty",
      tone: "text-muted-foreground",
      spark: throughput.map((row) => row.proposals),
    },
    {
      label: "Stale changes",
      value: String(staleInRange.length),
      note: staleInRange.length ? "base moved · agent must rebase" : "must stay 0 · ok",
      tone: staleInRange.length ? "text-status-validating" : "text-status-done",
      spark: outcomes.map((row) => row.stale),
    },
  ];

  return (
    <div className="flex flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Overview</h1>
        <span className="text-xs text-muted-foreground">
          {workspace.project?.name ?? "project"} · {repositories.data?.repositories.length ?? 0}{" "}
          repositories · {workspace.agents.length} agents
        </span>
        <span className="flex-1" />
        <Segmented<Range>
          label="Period"
          value={range}
          onValueChange={(next) => void navigate({ search: { range: next } })}
          options={RANGES}
        />
      </div>

      {workspace.projectId === null && (
        <Card className="px-3.5 py-3 text-xs text-muted-foreground">
          No project yet.{" "}
          {workspace.readsCatalog && (
            <>
              <Link to="/organization">Create one from the organization</Link>, then register a
              repository and add tasks.
            </>
          )}
        </Card>
      )}

      <NeedsYou tasks={taskList} changes={changeList} />

      <section
        aria-label="Key figures"
        className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-2.5"
      >
        {kpis.map((kpi) => (
          <Card key={kpi.label} className="flex flex-col gap-1 px-3.5 py-3">
            <span className="text-xs text-muted-foreground">{kpi.label}</span>
            <div className="flex items-end gap-2.5">
              <span className="text-2xl font-semibold tracking-[-0.02em]">{kpi.value}</span>
              {kpi.spark && <Sparkline values={kpi.spark} />}
            </div>
            <span className={`text-xs ${kpi.tone}`}>{kpi.note}</span>
          </Card>
        ))}
      </section>

      <div className="grid grid-cols-[repeat(auto-fit,minmax(380px,1fr))] gap-2.5">
        <Card aria-label="Throughput chart">
          <CardHeader>
            <CardTitle>Throughput · claims and proposals</CardTitle>
            <CardDescription>per {range === "24h" ? "hour" : "day"}</CardDescription>
            <span className="flex-1" />
            <Legend
              items={[
                { label: "Claims", color: "var(--chart-1)" },
                { label: "Proposals", color: "var(--chart-2)" },
              ]}
            />
          </CardHeader>
          <div className="h-[230px] px-2 pt-3.5 pb-2">
            {canReadLog ? (
              <ResponsiveContainer width="100%" height="100%">
                <LineChart data={throughput} margin={{ top: 4, right: 12, left: -18, bottom: 0 }}>
                  <CartesianGrid {...grid} />
                  <XAxis dataKey="start" tickFormatter={bucketLabel} {...axis} minTickGap={24} />
                  <YAxis allowDecimals={false} {...axis} axisLine={false} width={40} />
                  <Tooltip
                    cursor={{ stroke: "#52525b", strokeDasharray: "3 3" }}
                    content={
                      <ChartTooltipContent labelFormatter={(label) => bucketLabel(Number(label))} />
                    }
                  />
                  <Line
                    type="monotone"
                    dataKey="claims"
                    name="Claims"
                    stroke="var(--chart-1)"
                    strokeWidth={2}
                    dot={false}
                  />
                  <Line
                    type="monotone"
                    dataKey="proposals"
                    name="Proposals"
                    stroke="var(--chart-2)"
                    strokeWidth={2}
                    dot={false}
                  />
                </LineChart>
              </ResponsiveContainer>
            ) : (
              <Empty>Reading the change log needs the operator token.</Empty>
            )}
          </div>
          {truncated && (
            <p className="m-0 px-3.5 pb-2.5 text-[11px] text-faint">
              Shows the newest 1000 log rows of each kind.
            </p>
          )}
        </Card>

        <Card aria-label="Change outcomes chart">
          <CardHeader>
            <CardTitle>Changes by outcome</CardTitle>
            <CardDescription>by proposal {range === "24h" ? "hour" : "day"}</CardDescription>
            <span className="flex-1" />
            <Legend
              shape="square"
              items={OUTCOMES.map((outcome) => ({
                label: outcome[0]?.toUpperCase() + outcome.slice(1),
                color: OUTCOME_COLORS[outcome],
              }))}
            />
          </CardHeader>
          <div className="h-[230px] px-2 pt-3.5 pb-2">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={outcomes} margin={{ top: 4, right: 12, left: -18, bottom: 0 }}>
                <CartesianGrid {...grid} />
                <XAxis dataKey="start" tickFormatter={bucketLabel} {...axis} minTickGap={24} />
                <YAxis allowDecimals={false} {...axis} axisLine={false} width={40} />
                <Tooltip
                  cursor={{ fill: "#ffffff08" }}
                  content={
                    <ChartTooltipContent labelFormatter={(label) => bucketLabel(Number(label))} />
                  }
                />
                {OUTCOMES.map((outcome) => (
                  <Bar
                    key={outcome}
                    dataKey={outcome}
                    name={outcome[0]?.toUpperCase() + outcome.slice(1)}
                    stackId="outcome"
                    fill={OUTCOME_COLORS[outcome]}
                    maxBarSize={22}
                  />
                ))}
              </BarChart>
            </ResponsiveContainer>
          </div>
        </Card>
      </div>

      <div className="flex flex-wrap items-start gap-2.5">
        <Card aria-label="Tasks" className="min-w-0 flex-[999_1_640px]">
          <CardHeader>
            <CardTitle>Tasks</CardTitle>
            <CardDescription>open work, newest first in each state</CardDescription>
            <span className="flex-1" />
            <TaskTableHints />
          </CardHeader>
          {tasks.isError ? (
            <Empty>Tasks could not be read.</Empty>
          ) : (
            <TaskTable tasks={taskList} grouped maxHeight={420} />
          )}
        </Card>
        <LiveEvents />
      </div>
    </div>
  );
}

function LiveEvents() {
  const { can, agentName } = useWorkspace();
  const live = useLive();
  const commits = live.commits.slice(0, 12);
  return (
    <Card aria-label="Live events" className="min-w-0 flex-[1_1_300px]">
      <CardHeader>
        <CardTitle>Live events</CardTitle>
        <span className="flex-1" />
        {live.status === "live" ? (
          <span className="flex items-center gap-1.5 text-xs text-status-done">
            <span className="size-1.5 rounded-full bg-status-done" />
            streaming
          </span>
        ) : (
          <span className="text-xs text-muted-foreground">{live.status}</span>
        )}
      </CardHeader>
      {!can(LOG_READ) ? (
        <Empty>The live stream needs the operator token.</Empty>
      ) : commits.length === 0 ? (
        <Empty>Waiting for the next commit…</Empty>
      ) : (
        <div className="flex flex-col py-1">
          {commits.map((commit) => {
            const line = describeCommit(commit, agentName);
            return (
              <div
                key={commit.position}
                className="grid grid-cols-[58px_1fr] gap-2 px-3.5 py-1.5 text-xs"
              >
                <span className="font-mono text-faint">{clock(commit.committed_at)}</span>
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[#e4e4e7]">{line.text}</span>
                  <span
                    className="truncate font-mono text-[11px]"
                    style={{ color: ACTOR_COLORS[line.actorKind ?? ""] ?? "var(--faint)" }}
                  >
                    {line.actor}
                  </span>
                </span>
              </div>
            );
          })}
          <Link to="/log" className="px-3.5 py-2 text-xs">
            Open the change log →
          </Link>
        </div>
      )}
    </Card>
  );
}
