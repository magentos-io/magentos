/**
 * Insights: how the team did over the last seven days against the seven
 * before, and the alert rules analytics evaluates. Analytics is optional:
 * without it the screen says so and shows nothing it would have to invent.
 */
import { firstValue, useAlerts, useMetrics } from "@/api/analytics";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { CARD, H2, PAGE } from "@/components/ui/layout";
import { compact } from "@/domain/atelier";
import { age } from "@/domain/format";
import type { AlertRule } from "@/gen/AlertRule";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

const DAY = 86_400_000;

const METRICS = [
  "attempt.success_rate",
  "attempt.duration_p50",
  "attempt.duration_p90",
  "task.time_to_claim_p50",
  "change.throughput",
  "usage.tokens",
] as const;

type Kpi = {
  label: string;
  hint: string;
  value: (result: MetricResult | null | undefined) => number | null;
  format: (value: number) => string;
  /** Whether a rise is good news. */
  higherIsBetter: boolean;
};

function duration(seconds: number): string {
  if (seconds < 90) return `${Math.round(seconds)} s`;
  if (seconds < 5400) return `${Math.round(seconds / 60)} min`;
  return `${(seconds / 3600).toFixed(1)} h`;
}

const KPIS: Kpi[] = [
  {
    label: "Attempt success",
    hint: "Attempts that ended well",
    value: (result) => firstValue(result, "attempt.success_rate"),
    format: (value) => `${Math.round(value * 100)}%`,
    higherIsBetter: true,
  },
  {
    label: "Typical attempt",
    hint: "Median attempt duration",
    value: (result) => firstValue(result, "attempt.duration_p50"),
    format: duration,
    higherIsBetter: false,
  },
  {
    label: "Long attempts",
    hint: "9 attempts in 10 end within",
    value: (result) => firstValue(result, "attempt.duration_p90"),
    format: duration,
    higherIsBetter: false,
  },
  {
    label: "Wait before pickup",
    hint: "Median time from ready to claimed",
    value: (result) => firstValue(result, "task.time_to_claim_p50"),
    format: duration,
    higherIsBetter: false,
  },
  {
    label: "Changes shipped",
    hint: "Integrated changes",
    value: (result) => firstValue(result, "change.throughput"),
    format: (value) => String(Math.round(value)),
    higherIsBetter: true,
  },
  {
    label: "Tokens per change",
    hint: "Tokens used for each change shipped",
    value: (result) => {
      const used = firstValue(result, "usage.tokens");
      const shipped = firstValue(result, "change.throughput");
      return used !== null && shipped ? used / shipped : null;
    },
    format: compact,
    higherIsBetter: false,
  },
];

/** Seven whole days ending tonight, `back` weeks ago: stable for a day, so cached. */
function week(now: number, back: number) {
  const today = new Date(now);
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime();
  const to = tomorrow - back * 7 * DAY;
  return { from: new Date(to - 7 * DAY).toISOString(), to: new Date(to).toISOString() };
}

export function InsightsPage() {
  const { projectId } = useWorkspace();
  const { now } = useAtelier();
  const query = (back: number): MetricQuery => ({
    metrics: [...METRICS],
    group_by: [],
    filters: projectId ? [{ dimension: "project", op: "eq", values: [projectId] }] : [],
    time: week(now, back),
  });
  const current = useMetrics(query(0));
  const previous = useMetrics(query(1));
  const alerts = useAlerts();

  if (current.isPending) {
    return (
      <div className={PAGE}>
        <p className="m-0 text-sm text-muted-foreground">Loading the figures…</p>
      </div>
    );
  }
  if (current.data == null) {
    return (
      <div className={PAGE}>
        <div className={`${CARD} flex flex-col gap-2 p-6`}>
          <h2 className={H2}>No analytics here</h2>
          <p className="m-0 text-sm text-muted-foreground">
            Insights come from the analytics service, which this deployment does not run or does not
            let you read. Everything else works without it.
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
      <p className="m-0 text-sm text-muted-foreground">
        The last seven days, compared with the seven before.
      </p>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-3.5">
        {KPIS.map((kpi) => (
          <KpiCard
            key={kpi.label}
            kpi={kpi}
            value={kpi.value(current.data)}
            before={kpi.value(previous.data)}
          />
        ))}
      </div>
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

function KpiCard({
  kpi,
  value,
  before,
}: {
  kpi: Kpi;
  value: number | null;
  before: number | null;
}) {
  const change =
    value !== null && before !== null && before !== 0 ? (value - before) / before : null;
  const better =
    change === null || Math.abs(change) < 0.01 ? null : change > 0 === kpi.higherIsBetter;
  return (
    <article className={`${CARD} flex flex-col gap-1.5 p-[18px]`}>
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
    </article>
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
