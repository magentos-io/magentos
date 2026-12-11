/**
 * What analytics knows about one task: its attempts, time, tokens, and cost,
 * each beside the project's average over the last 30 days so a figure means
 * something, then how its attempts ended, where their time went, and which
 * checks failed. Analytics is optional: without it the tab says so.
 */
import { describeFailure, firstValue, records, useMetrics } from "@/api/analytics";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { compact } from "@/domain/atelier";
import { duration } from "@/features/insights/kpis";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";

const DAY = 86_400_000;
/** The days the project's average covers. */
const REFERENCE_DAYS = 30;

const OUTCOME: Record<string, string> = {
  integrated: "Integrated",
  not_integrated: "Ended, not integrated",
  released: "Released by the agent",
  expired: "Lease expired",
};

const PHASE: Record<string, string> = {
  clone: "Cloning",
  prepare: "Preparing",
  harness: "Agent working",
  checks: "Running checks",
  push: "Pushing",
};

/** Whole days up to tonight: the same for a day, so the answers are cached. */
function tonight(now: number): number {
  const today = new Date(now);
  return new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime();
}

const dollars = (value: number) => `$${value.toFixed(2)}`;
const percent = (value: number) => `${Math.round(value * 100)}%`;

type Tile = { label: string; value: string; hint: string };

export function TaskInsights({
  taskId,
  projectId,
  createdAt,
  now,
}: {
  taskId: string;
  projectId: string;
  createdAt: string;
  now: number;
}) {
  const to = tonight(now);
  const since = new Date(createdAt);
  const own = {
    from: new Date(since.getFullYear(), since.getMonth(), since.getDate()).toISOString(),
    to: new Date(to).toISOString(),
  };
  const mine = [{ dimension: "task", op: "eq" as const, values: [taskId] }];
  const ask = (metrics: string[], group_by: string[]): MetricQuery => ({
    metrics,
    group_by,
    filters: mine,
    time: own,
  });
  const totals = useMetrics(
    ask(
      [
        "attempt.started",
        "attempt.ended",
        "attempt.success_rate",
        "attempt.duration_p50",
        "usage.tokens",
        "usage.cost",
        "change.lead_time_p50",
      ],
      [],
    ),
  );
  const reference = useMetrics({
    metrics: ["attempt.started", "attempt.duration_p50", "usage.tokens", "usage.cost"],
    group_by: [],
    filters: [{ dimension: "project", op: "eq", values: [projectId] }],
    time: {
      from: new Date(to - REFERENCE_DAYS * DAY).toISOString(),
      to: new Date(to).toISOString(),
    },
  });
  const outcomes = useMetrics(ask(["attempt.ended"], ["outcome"]));
  const phases = useMetrics(ask(["phase.duration_p50"], ["phase"]));
  const checks = useMetrics(ask(["check.pass_rate", "check.duration_p50"], ["check"]));

  if (totals.isPending) return <Empty>Loading the figures…</Empty>;
  if (totals.isError) {
    return (
      <Card aria-label="Task insights">
        <Empty>Analytics did not answer: {describeFailure(totals.error)}</Empty>
      </Card>
    );
  }
  if (totals.data == null) {
    return (
      <Card aria-label="Task insights">
        <Empty>Insights come from the analytics service, which this deployment does not run.</Empty>
      </Card>
    );
  }

  const started = firstValue(totals.data, "attempt.started");
  if (!started) {
    return (
      <Card aria-label="Task insights">
        <Empty>No attempt measured yet. Figures appear once an agent claims the task.</Empty>
      </Card>
    );
  }
  const read = (metric: string) => firstValue(totals.data, metric);
  const base = (metric: string) => firstValue(reference.data, metric);
  const perAttempt = (attempts: number | null, value: number | null) =>
    value !== null && attempts ? value / attempts : null;
  const projectStarted = base("attempt.started");
  const tokens = read("usage.tokens");
  const cost = read("usage.cost");
  const ended = read("attempt.ended");
  const success = read("attempt.success_rate");
  const typical = read("attempt.duration_p50");
  const lead = read("change.lead_time_p50");

  const versus = (own: number | null, other: number | null, format: (value: number) => string) =>
    other === null ? "" : own === null ? "" : ` · project average ${format(other)}`;
  const tokensEach = perAttempt(started, tokens);
  const costEach = perAttempt(started, cost);
  const tiles: Tile[] = [
    {
      label: "Attempts",
      value: String(Math.round(started)),
      hint:
        ended === null
          ? "None ended yet"
          : `${Math.round(ended)} ended${success === null ? "" : ` · ${percent(success)} succeeded`}`,
    },
    {
      label: "Typical attempt",
      value: typical === null ? "—" : duration(typical),
      hint: `Median duration${versus(typical, base("attempt.duration_p50"), duration)}`,
    },
    {
      label: "Tokens",
      value: tokens === null ? "—" : compact(tokens),
      hint: `${tokensEach === null ? "Not reported" : `${compact(tokensEach)} per attempt`}${versus(
        tokensEach,
        perAttempt(projectStarted, base("usage.tokens")),
        compact,
      )}`,
    },
    {
      label: "Cost",
      value: cost === null ? "—" : dollars(cost),
      hint: `${costEach === null ? "No price for the model" : `${dollars(costEach)} per attempt`}${versus(
        costEach,
        perAttempt(projectStarted, base("usage.cost")),
        dollars,
      )}`,
    },
    {
      label: "Lead time",
      value: lead === null ? "—" : duration(lead),
      hint: lead === null ? "Not integrated yet" : "From creation to integration",
    },
  ];

  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-[repeat(auto-fill,minmax(170px,1fr))] gap-3">
        {tiles.map((tile) => (
          <Card key={tile.label} aria-label={tile.label}>
            <div className="flex flex-col gap-1 px-3.5 py-3">
              <span className="text-xs font-semibold text-muted-foreground">{tile.label}</span>
              <span className="text-2xl leading-none font-semibold">{tile.value}</span>
              <span className="text-[11px] text-muted-foreground">{tile.hint}</span>
            </div>
          </Card>
        ))}
      </div>
      <Rows
        title="How attempts ended"
        description="one row per way an attempt ended"
        result={outcomes.data}
        dimension="outcome"
        row={(row) => ({
          name: OUTCOME[String(row.outcome)] ?? String(row.outcome),
          value: `${Math.round(Number(row["attempt.ended"]))}`,
        })}
      />
      <Rows
        title="Where the time went"
        description="median duration of each phase, as the runner reported it"
        result={phases.data}
        dimension="phase"
        row={(row) => ({
          name: PHASE[String(row.phase)] ?? String(row.phase),
          value:
            typeof row["phase.duration_p50"] === "number"
              ? duration(row["phase.duration_p50"])
              : "—",
        })}
      />
      <Rows
        title="Checks"
        description="local check runs, as the runner reported them"
        result={checks.data}
        dimension="check"
        row={(row) => ({
          name: String(row.check),
          value: `${
            typeof row["check.pass_rate"] === "number" ? percent(row["check.pass_rate"]) : "—"
          } passed${
            typeof row["check.duration_p50"] === "number"
              ? ` · ${duration(row["check.duration_p50"])}`
              : ""
          }`,
          warn: typeof row["check.pass_rate"] === "number" && row["check.pass_rate"] < 1,
        })}
      />
    </div>
  );
}

function Rows({
  title,
  description,
  result,
  dimension,
  row,
}: {
  title: string;
  description: string;
  result: MetricResult | null | undefined;
  dimension: string;
  row: (record: Record<string, unknown>) => { name: string; value: string; warn?: boolean };
}) {
  const rows = records(result).filter((record) => typeof record[dimension] === "string");
  if (rows.length === 0) return null;
  return (
    <Card aria-label={title}>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
        <CardDescription>{description}</CardDescription>
      </CardHeader>
      {rows.map((record) => {
        const { name, value, warn } = row(record);
        return (
          <div
            key={name}
            className="flex items-center justify-between gap-3 border-b border-row px-3.5 py-2.5 text-[13px] last:border-b-0"
          >
            <span>{name}</span>
            <span className={warn ? "font-mono text-xs text-destructive" : "font-mono text-xs"}>
              {value}
            </span>
          </div>
        );
      })}
    </Card>
  );
}
