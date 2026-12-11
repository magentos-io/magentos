/**
 * What stands behind a figure of Insights: the same figure cut by agent,
 * harness, model, or repository, the worst first, each against the week
 * before. For the success rate it also says how attempts ended and which
 * checks fail, the two questions a drop raises.
 */
import { Link } from "@tanstack/react-router";
import { describeFailure, records, useMetrics } from "@/api/analytics";
import { useRepositories } from "@/api/queries";
import { CARD, H2, PILL, PILL_ON } from "@/components/ui/layout";
import { shortUuid } from "@/domain/format";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";
import { BREAKDOWN_LABEL, BREAKDOWNS, type Breakdown, type Kpi, week } from "./kpis";

/** Groups listed before the rest are counted. */
const ROWS = 10;

/** Attempts that end with each outcome, in the words of an operator. */
const OUTCOME: Record<string, string> = {
  integrated: "Integrated",
  not_integrated: "Ended, not integrated",
  released: "Released by the agent",
  expired: "Lease expired",
};

type Group = {
  key: string | null;
  values: Record<string, number | null>;
};

/** One group per row, the metrics of the row by name. */
function groups(result: MetricResult | null | undefined, dimension: string): Group[] {
  return records(result).map((row) => ({
    key: typeof row[dimension] === "string" ? (row[dimension] as string) : null,
    values: Object.fromEntries(
      Object.entries(row)
        .filter(([name]) => name !== dimension)
        .map(([name, value]) => [name, typeof value === "number" ? value : null]),
    ),
  }));
}

export function BreakdownPanel({
  kpi,
  by,
  now,
  projectId,
}: {
  kpi: Kpi;
  by: Breakdown;
  now: number;
  projectId: string | null;
}) {
  const { agents = [] } = useWorkspace();
  const repositories = useRepositories(projectId);
  const names = new Map<string, string>(
    by === "agent"
      ? agents.map((agent) => [agent.id, agent.name])
      : by === "repository"
        ? (repositories.data?.repositories ?? []).map((repo) => [repo.id, repo.name])
        : [],
  );
  const label = (key: string | null) =>
    key === null
      ? "Unknown"
      : (names.get(key) ?? (by === "agent" || by === "repository" ? shortUuid(key) : key));

  const metrics = [...new Set([...kpi.metrics, kpi.volume.metric])];
  const query = (back: number): MetricQuery => ({
    metrics,
    group_by: [by],
    filters: projectId ? [{ dimension: "project", op: "eq", values: [projectId] }] : [],
    time: week(now, back),
  });
  const current = useMetrics(query(0));
  const previous = useMetrics(query(1));

  const before = new Map(
    groups(previous.data, by).map((group) => [
      group.key,
      kpi.compute((m) => group.values[m] ?? null),
    ]),
  );
  const rows = groups(current.data, by)
    .map((group) => ({
      key: group.key,
      value: kpi.compute((metric) => group.values[metric] ?? null),
      volume: group.values[kpi.volume.metric] ?? null,
      before: before.get(group.key) ?? null,
    }))
    // The worst first: that is where a person looks.
    .sort((a, b) => {
      if (a.value === null || b.value === null)
        return Number(a.value === null) - Number(b.value === null);
      return kpi.higherIsBetter ? a.value - b.value : b.value - a.value;
    });

  return (
    <section className="flex flex-col gap-3.5" aria-labelledby="breakdown">
      <div className="flex flex-wrap items-baseline justify-between gap-3">
        <h2 id="breakdown" className={H2}>
          {kpi.label}, by {BREAKDOWN_LABEL[by].toLowerCase()}
        </h2>
        <nav aria-label="Cut by" className="flex flex-wrap gap-2">
          {BREAKDOWNS.map((dimension) => (
            <Link
              key={dimension}
              to="/insights"
              search={(prev) => ({ ...prev, by: dimension })}
              className={dimension === by ? PILL_ON : PILL}
              aria-current={dimension === by ? "true" : undefined}
            >
              {BREAKDOWN_LABEL[dimension]}
            </Link>
          ))}
        </nav>
      </div>
      {current.isError ? (
        <div className={`${CARD} p-5 text-sm text-destructive`} role="alert">
          {describeFailure(current.error)}
        </div>
      ) : rows.length === 0 ? (
        <div className={`${CARD} p-5 text-sm text-muted-foreground`}>
          {current.isPending ? "Loading…" : `Nothing measured by ${by} in the last seven days.`}
        </div>
      ) : (
        <div className={`${CARD} overflow-hidden`}>
          {rows.slice(0, ROWS).map((row) => (
            <GroupRow key={row.key ?? "unknown"} kpi={kpi} name={label(row.key)} row={row} />
          ))}
          {rows.length > ROWS && (
            <div className="px-[18px] py-2.5 text-xs text-muted-foreground">
              and {rows.length - ROWS} more
            </div>
          )}
        </div>
      )}
      {kpi.key === "success" && <WhyItFails now={now} projectId={projectId} />}
    </section>
  );
}

function GroupRow({
  kpi,
  name,
  row,
}: {
  kpi: Kpi;
  name: string;
  row: { value: number | null; volume: number | null; before: number | null };
}) {
  const change =
    row.value !== null && row.before !== null && row.before !== 0
      ? (row.value - row.before) / row.before
      : null;
  const better =
    change === null || Math.abs(change) < 0.01 ? null : change > 0 === kpi.higherIsBetter;
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-row px-[18px] py-3 last:border-b-0">
      <span className="min-w-0 flex-[1_1_200px] truncate text-sm" title={name}>
        {name}
      </span>
      <span className="font-display text-lg font-semibold">
        {row.value === null ? "—" : kpi.format(row.value)}
      </span>
      <span
        className={cn(
          "w-24 text-xs font-semibold",
          better === null
            ? "text-muted-foreground"
            : better
              ? "text-[#0a5e56]"
              : "text-destructive",
        )}
      >
        {better === null || change === null
          ? ""
          : `${change > 0 ? "▲" : "▼"} ${Math.round(Math.abs(change) * 100)}%`}
      </span>
      <span className="w-28 text-right text-xs text-muted-foreground">
        {row.volume === null ? "" : `${kpi.volume.format(row.volume)} ${kpi.volume.label}`}
      </span>
    </div>
  );
}

/** How attempts ended, and the checks that fail: what a falling success rate asks next. */
function WhyItFails({ now, projectId }: { now: number; projectId: string | null }) {
  const filters: MetricQuery["filters"] = projectId
    ? [{ dimension: "project", op: "eq", values: [projectId] }]
    : [];
  const time = week(now, 0);
  const endings = useMetrics({
    metrics: ["attempt.ended"],
    group_by: ["outcome"],
    filters,
    time,
  });
  const checks = useMetrics({
    metrics: ["check.pass_rate"],
    group_by: ["check"],
    filters,
    time,
  });
  const ended = groups(endings.data, "outcome").sort(
    (a, b) => (b.values["attempt.ended"] ?? 0) - (a.values["attempt.ended"] ?? 0),
  );
  const total = ended.reduce((sum, group) => sum + (group.values["attempt.ended"] ?? 0), 0);
  const failing = groups(checks.data, "check")
    .filter((group) => (group.values["check.pass_rate"] ?? 1) < 1)
    .sort((a, b) => (a.values["check.pass_rate"] ?? 1) - (b.values["check.pass_rate"] ?? 1))
    .slice(0, 5);
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(280px,1fr))] gap-3.5">
      <article className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h3 className="m-0 text-[13px] font-semibold text-soft">How attempts ended</h3>
        {total === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">No attempt ended in this period.</p>
        ) : (
          ended.map((group) => {
            const n = group.values["attempt.ended"] ?? 0;
            return (
              <div key={group.key ?? "unknown"} className="flex flex-col gap-1">
                <div className="flex justify-between text-sm">
                  <span>{OUTCOME[group.key ?? ""] ?? group.key ?? "Unknown"}</span>
                  <span className="text-muted-foreground">
                    {Math.round(n)} · {Math.round((n / total) * 100)}%
                  </span>
                </div>
                <div aria-hidden className="h-1.5 rounded-full bg-surface-2">
                  <div
                    className={cn(
                      "h-full rounded-full",
                      group.key === "integrated" ? "bg-[#0e8a7e]" : "bg-[#d93036]/70",
                    )}
                    style={{ width: `${(n / total) * 100}%` }}
                  />
                </div>
              </div>
            );
          })
        )}
        <Link to="/tasks" search={{ status: "attention" }} className="mt-1 text-xs font-semibold">
          Open the tasks that need attention
        </Link>
      </article>
      <article className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h3 className="m-0 text-[13px] font-semibold text-soft">Checks that fail</h3>
        {failing.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">
            {checks.isPending ? "Loading…" : "Every check passed in this period."}
          </p>
        ) : (
          failing.map((group) => (
            <div key={group.key ?? "unknown"} className="flex justify-between gap-3 text-sm">
              <span className="min-w-0 truncate font-mono text-[13px]">
                {group.key ?? "Unknown"}
              </span>
              <span className="text-destructive">
                {Math.round((group.values["check.pass_rate"] ?? 0) * 100)}% pass
              </span>
            </div>
          ))
        )}
      </article>
    </div>
  );
}
