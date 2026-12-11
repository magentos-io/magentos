/**
 * Insights: what is going on now, pushed by analytics' live stream, how the
 * team did over the last seven days against the seven before, and the alert
 * rules analytics evaluates. Analytics is optional: without it the screen
 * says so and shows nothing it would have to invent; without the live stream
 * the figures below still refresh every minute.
 */
import { Link, useSearch } from "@tanstack/react-router";
import type { ReactNode } from "react";
import {
  describeFailure,
  firstValue,
  useAlerts,
  useAnalyticsLive,
  useMetrics,
} from "@/api/analytics";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { CARD, H2, PAGE } from "@/components/ui/layout";
import { compact } from "@/domain/atelier";
import { age, taskLabel } from "@/domain/format";
import type { AlertRule } from "@/gen/AlertRule";
import type { LiveAttempt } from "@/gen/LiveAttempt";
import type { LiveSnapshot } from "@/gen/LiveSnapshot";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";
import { BreakdownPanel } from "./BreakdownPanel";
import { HEADLINE_METRICS, KPIS, type Kpi, kpiOf, week } from "./kpis";

export function InsightsPage() {
  const { projectId } = useWorkspace();
  const { now } = useAtelier();
  const { kpi: chosen, by = "agent" } = useSearch({ from: "/insights" });
  const opened = kpiOf(chosen);
  const query = (back: number): MetricQuery => ({
    metrics: [...HEADLINE_METRICS],
    group_by: [],
    filters: projectId ? [{ dimension: "project", op: "eq", values: [projectId] }] : [],
    time: week(now, back),
  });
  const current = useMetrics(query(0));
  const previous = useMetrics(query(1));
  const alerts = useAlerts();
  // Only once analytics answered: a deployment without it is not asked again.
  const live = useAnalyticsLive(current.data != null);

  if (current.isPending) {
    return (
      <div className={PAGE}>
        <p className="m-0 text-sm text-muted-foreground">Loading the figures…</p>
      </div>
    );
  }
  if (current.isError) {
    return (
      <div className={PAGE}>
        <div className={`${CARD} flex flex-col gap-2 p-6`} role="alert">
          <h2 className={H2}>Analytics did not answer</h2>
          <p className="m-0 text-sm text-muted-foreground">
            The analytics service refused or could not be reached. Nothing else is affected.
          </p>
          <p className="m-0 font-mono text-xs text-muted-foreground">
            {describeFailure(current.error)}
          </p>
        </div>
      </div>
    );
  }
  if (current.data == null) {
    return (
      <div className={PAGE}>
        <div className={`${CARD} flex flex-col gap-2 p-6`}>
          <h2 className={H2}>No analytics here</h2>
          <p className="m-0 text-sm text-muted-foreground">
            Insights come from the analytics service, which this deployment does not run. Everything
            else works without it.
          </p>
        </div>
      </div>
    );
  }

  const rules = (alerts.data?.rules ?? []).filter(
    (rule) => !rule.project || rule.project === projectId,
  );
  return (
    <div className={PAGE}>
      <LivePanel snapshot={live.snapshot} error={live.error} projectId={projectId} now={now} />
      <p className="m-0 text-sm text-muted-foreground">
        The last seven days, compared with the seven before. Open a figure to see what stands behind
        it.
      </p>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-3.5">
        {KPIS.map((kpi) => (
          <KpiCard
            key={kpi.key}
            kpi={kpi}
            value={headlineOf(kpi, current.data)}
            before={headlineOf(kpi, previous.data)}
            open={kpi.key === opened?.key}
          />
        ))}
      </div>
      {opened && <BreakdownPanel kpi={opened} by={by} now={now} projectId={projectId} />}
      {alerts.data && (
        <section className="flex flex-col gap-3.5" aria-labelledby="alerts">
          <h2 id="alerts" className={H2}>
            Alerts
          </h2>
          {rules.length === 0 ? (
            <div className={`${CARD} p-5 text-sm text-muted-foreground`}>
              No alert rule watches this project.
            </div>
          ) : (
            <div className={`${CARD} overflow-hidden`}>
              {rules.map((rule) => (
                <AlertRow key={rule.name} rule={rule} now={now} />
              ))}
            </div>
          )}
        </section>
      )}
    </div>
  );
}

/** Running attempts listed; the rest are counted. */
const LIVE_ROWS = 8;

function LivePanel({
  snapshot,
  error,
  projectId,
  now,
}: {
  snapshot: LiveSnapshot | null;
  error: string | null;
  projectId: string | null;
  now: number;
}) {
  const heading = (
    <h2 id="live" className={`${H2} flex items-center gap-2`}>
      <span
        aria-hidden
        className={cn(
          "size-2 rounded-full",
          snapshot && !error ? "animate-pulse bg-[#0e8a7e]" : "bg-muted-foreground",
        )}
      />
      Live
    </h2>
  );
  if (!snapshot) {
    return (
      <section className="flex flex-col gap-3.5" aria-labelledby="live">
        {heading}
        <div className={`${CARD} p-5 text-sm text-muted-foreground`}>
          {error
            ? `The live view is unavailable: ${error}. The figures below refresh every minute.`
            : "Connecting to the live view…"}
        </div>
      </section>
    );
  }
  const mine = <T extends { project_id: string | null }>(rows: T[]) =>
    projectId ? rows.filter((row) => row.project_id === projectId) : rows;
  const running = mine(snapshot.running);
  const queues = mine(snapshot.queues);
  const runningTotal = projectId ? running.length : snapshot.running_total;
  const waitingTotal = projectId
    ? queues.reduce((sum, queue) => sum + queue.waiting, 0)
    : snapshot.waiting_total;
  const silent = running.filter((attempt) => attempt.silent).length;
  const oldest = queues.reduce<string | null>(
    (first, queue) => (first === null || queue.oldest_since < first ? queue.oldest_since : first),
    null,
  );
  const { slots, recent } = snapshot;
  const claimed = recent.reduce((sum, minute) => sum + minute.claimed, 0);
  const ended = recent.reduce((sum, minute) => sum + minute.ended, 0);
  const integrated = recent.reduce((sum, minute) => sum + minute.integrated, 0);
  const cost = recent.reduce((sum, minute) => sum + minute.cost_usd, 0);
  const busiest = Math.max(1, ...recent.map((minute) => minute.claimed + minute.ended));
  return (
    <section className="flex flex-col gap-3.5" aria-labelledby="live">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        {heading}
        <span className="text-xs text-muted-foreground">
          {error
            ? "Reconnecting…"
            : snapshot.freshness.lag_seconds == null
              ? "No event applied yet"
              : `Facts ${Math.round(snapshot.freshness.lag_seconds * 10) / 10}s behind the events`}
          {snapshot.alerts.length > 0 && (
            <span className="ml-2 font-semibold text-destructive">
              {snapshot.alerts.length} alert{snapshot.alerts.length > 1 ? "s" : ""} firing
            </span>
          )}
        </span>
      </div>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-3.5">
        <LiveTile
          label="Running now"
          value={String(runningTotal)}
          hint={silent > 0 ? `${silent} silent: no renewal for 2 min` : "Attempts holding a lease"}
          warn={silent > 0}
        />
        <LiveTile
          label="Waiting"
          value={String(waitingTotal)}
          hint={oldest ? `The oldest for ${age(oldest, now)}` : "No task waits for a claim"}
        />
        <LiveTile
          label="Runner slots"
          value={`${slots.busy}/${slots.busy + slots.idle}`}
          hint={
            slots.stale > 0
              ? `${slots.stale} busy past their reservation`
              : `Busy, on ${slots.hosts} host${slots.hosts === 1 ? "" : "s"}`
          }
          warn={slots.stale > 0}
        />
        <LiveTile
          label={`Last ${recent.length} min`}
          value={`$${cost.toFixed(2)}`}
          hint={`${claimed} claimed · ${ended} ended · ${integrated} integrated`}
        >
          <div aria-hidden className="mt-1 flex h-6 items-end gap-[2px]">
            {recent.map((minute) => (
              <span
                key={minute.minute}
                className="flex-1 rounded-sm bg-[#0e8a7e]/60"
                style={{
                  height: `${Math.max(8, ((minute.claimed + minute.ended) / busiest) * 100)}%`,
                }}
              />
            ))}
          </div>
        </LiveTile>
      </div>
      {running.length > 0 && (
        <div className={`${CARD} overflow-hidden`}>
          {running.slice(0, LIVE_ROWS).map((attempt) => (
            <RunningRow
              key={`${attempt.task_id}:${attempt.lease_epoch}`}
              attempt={attempt}
              now={now}
            />
          ))}
          {running.length > LIVE_ROWS && (
            <div className="px-[18px] py-2.5 text-xs text-muted-foreground">
              and {running.length - LIVE_ROWS} more
            </div>
          )}
        </div>
      )}
    </section>
  );
}

function LiveTile({
  label,
  value,
  hint,
  warn = false,
  children,
}: {
  label: string;
  value: string;
  hint: string;
  warn?: boolean;
  children?: ReactNode;
}) {
  return (
    <article className={`${CARD} flex flex-col gap-1.5 p-[18px]`}>
      <span className="text-[13px] font-semibold text-soft">{label}</span>
      <span className="font-display text-[28px] leading-none font-semibold">{value}</span>
      <span className={cn("text-xs", warn ? "text-destructive" : "text-muted-foreground")}>
        {hint}
      </span>
      {children}
    </article>
  );
}

const PHASES: Record<string, string> = {
  clone: "Cloning",
  prepare: "Preparing",
  harness: "Agent working",
  checks: "Running checks",
  push: "Pushing",
};

function RunningRow({ attempt, now }: { attempt: LiveAttempt; now: number }) {
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-row px-[18px] py-3 last:border-b-0">
      <Link
        to="/tasks/$taskId"
        params={{ taskId: attempt.task_id }}
        className="font-mono text-[13px] text-foreground"
        title={attempt.task_id}
      >
        {taskLabel(attempt.task_id)}
      </Link>
      <span className="text-sm">
        {attempt.phase ? (PHASES[attempt.phase] ?? attempt.phase) : "Claimed"}
      </span>
      <span className="text-xs text-muted-foreground">
        for {age(attempt.claimed_at, now)}
        {attempt.harness ? ` · ${attempt.harness}` : ""}
      </span>
      <span className="ml-auto text-xs text-muted-foreground">
        {compact(attempt.input_tokens + attempt.output_tokens)} tokens
        {attempt.cost_usd == null ? "" : ` · $${attempt.cost_usd.toFixed(2)}`}
      </span>
      {attempt.silent && (
        <span className="rounded-full bg-[#fdecec] px-2 py-1 text-[11px] font-semibold text-destructive">
          Silent
        </span>
      )}
    </div>
  );
}

/** A figure of the headline row: the first row of a query without groups. */
function headlineOf(kpi: Kpi, result: MetricResult | null | undefined): number | null {
  return kpi.compute((metric) => firstValue(result, metric));
}

function KpiCard({
  kpi,
  value,
  before,
  open,
}: {
  kpi: Kpi;
  value: number | null;
  before: number | null;
  open: boolean;
}) {
  const change =
    value !== null && before !== null && before !== 0 ? (value - before) / before : null;
  const better =
    change === null || Math.abs(change) < 0.01 ? null : change > 0 === kpi.higherIsBetter;
  return (
    <Link
      to="/insights"
      // A second click closes it.
      search={(prev) => ({ ...prev, kpi: open ? undefined : kpi.key })}
      aria-current={open ? "true" : undefined}
      aria-label={`${kpi.label}: ${open ? "close" : "see"} the breakdown`}
      className={cn(
        CARD,
        "flex flex-col gap-1.5 p-[18px] text-foreground no-underline hover:border-ink",
        open && "border-ink ring-1 ring-ink",
      )}
    >
      <span className="text-[13px] font-semibold text-soft">{kpi.label}</span>
      <span className="font-display text-[28px] leading-none font-semibold">
        {value === null ? "—" : kpi.format(value)}
      </span>
      <span className="text-xs text-muted-foreground">{kpi.hint}</span>
      {better !== null && change !== null && (
        <span
          className={cn("text-xs font-semibold", better ? "text-[#0a5e56]" : "text-destructive")}
        >
          {change > 0 ? "▲" : "▼"} {Math.round(Math.abs(change) * 100)}% on the week before
        </span>
      )}
    </Link>
  );
}

function AlertRow({ rule, now }: { rule: AlertRule; now: number }) {
  const { state } = rule;
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-row px-[18px] py-3 last:border-b-0">
      <span
        className={cn(
          "inline-flex flex-none items-center gap-1.5 rounded-full px-2 py-1 text-[11px] font-semibold",
          state.firing ? "bg-[#fdecec] text-destructive" : "bg-[#e1f3f0] text-[#0a5e56]",
        )}
      >
        <span
          aria-hidden
          className={cn("size-[7px] rounded-full", state.firing ? "bg-[#d93036]" : "bg-[#0e8a7e]")}
        />
        {state.firing ? "Firing" : "OK"}
      </span>
      <div className="flex min-w-0 flex-[1_1_240px] flex-col">
        <span className="font-mono text-[13px] text-foreground">{rule.name}</span>
        <span className="text-xs text-muted-foreground">{rule.description}</span>
      </div>
      <span className="text-xs text-muted-foreground">
        {state.value == null ? "nothing measured" : `value ${Math.round(state.value * 100) / 100}`}
        {state.since
          ? ` · ${state.firing ? "since" : "resolved"} ${age(state.since, now)} ago`
          : ""}
      </span>
    </div>
  );
}
