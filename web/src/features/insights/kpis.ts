/**
 * The figures Insights tracks, and the dimensions a figure can be cut by. A
 * figure is computed from named metrics, so the same definition serves the
 * headline (one value) and its breakdown (one value per agent, harness…).
 */

import { lastDays } from "@/domain/analytics";
import { compact } from "@/domain/atelier";
import { duration } from "@/domain/format";

/** The keys `?kpi=` accepts. */
export const KPI_KEYS = [
  "success",
  "duration",
  "long",
  "wait",
  "shipped",
  "tokens",
  "cost",
] as const;
export type KpiKey = (typeof KPI_KEYS)[number];

/** What a breakdown cuts by, as `?by=` names it. */
export const BREAKDOWNS = ["agent", "harness", "model", "repository"] as const;
export type Breakdown = (typeof BREAKDOWNS)[number];

export const BREAKDOWN_LABEL: Record<Breakdown, string> = {
  agent: "Agent",
  harness: "Harness",
  model: "Model",
  repository: "Repository",
};

/** Reads one metric of the row being computed. */
export type Reader = (metric: string) => number | null;

export type Kpi = {
  key: KpiKey;
  label: string;
  hint: string;
  /** The metrics `compute` reads. */
  metrics: readonly string[];
  compute: (read: Reader) => number | null;
  format: (value: number) => string;
  /** Whether a rise is good news. */
  higherIsBetter: boolean;
  /** What a row of the breakdown weighs: the metric that says how many facts stand behind it. */
  volume: { metric: string; label: string; format: (value: number) => string };
};

const count = (value: number) => String(Math.round(value));
const dollars = (value: number) => `$${value.toFixed(2)}`;
const per = (top: number | null, bottom: number | null) =>
  top !== null && bottom ? top / bottom : null;

const ENDED = { metric: "attempt.ended", label: "attempts", format: count };

export const KPIS: readonly Kpi[] = [
  {
    key: "success",
    label: "Attempt success",
    hint: "Attempts that ended well",
    metrics: ["attempt.success_rate"],
    compute: (read) => read("attempt.success_rate"),
    format: (value) => `${Math.round(value * 100)}%`,
    higherIsBetter: true,
    volume: ENDED,
  },
  {
    key: "duration",
    label: "Typical attempt",
    hint: "Median attempt duration",
    metrics: ["attempt.duration_p50"],
    compute: (read) => read("attempt.duration_p50"),
    format: duration,
    higherIsBetter: false,
    volume: ENDED,
  },
  {
    key: "long",
    label: "Long attempts",
    hint: "9 attempts in 10 end within",
    metrics: ["attempt.duration_p90"],
    compute: (read) => read("attempt.duration_p90"),
    format: duration,
    higherIsBetter: false,
    volume: ENDED,
  },
  {
    key: "wait",
    label: "Wait before pickup",
    hint: "Median time from ready to claimed",
    metrics: ["task.time_to_claim_p50"],
    compute: (read) => read("task.time_to_claim_p50"),
    format: duration,
    higherIsBetter: false,
    volume: { metric: "attempt.started", label: "claims", format: count },
  },
  {
    key: "shipped",
    label: "Changes shipped",
    hint: "Integrated changes",
    metrics: ["change.throughput"],
    compute: (read) => read("change.throughput"),
    format: count,
    higherIsBetter: true,
    volume: { metric: "usage.cost", label: "spent", format: dollars },
  },
  {
    key: "tokens",
    label: "Tokens per change",
    hint: "Tokens used for each change shipped",
    metrics: ["usage.tokens", "change.throughput"],
    compute: (read) => per(read("usage.tokens"), read("change.throughput")),
    format: compact,
    higherIsBetter: false,
    volume: { metric: "change.throughput", label: "changes", format: count },
  },
  {
    key: "cost",
    label: "Cost per change",
    hint: "Model spend for each change shipped",
    metrics: ["usage.cost", "change.throughput"],
    compute: (read) => per(read("usage.cost"), read("change.throughput")),
    format: dollars,
    higherIsBetter: false,
    volume: { metric: "change.throughput", label: "changes", format: count },
  },
];

export const kpiOf = (key: KpiKey | undefined): Kpi | undefined =>
  KPIS.find((kpi) => kpi.key === key);

/** Every metric the headline row asks for. */
export const HEADLINE_METRICS: readonly string[] = [...new Set(KPIS.flatMap((kpi) => kpi.metrics))];

/** Seven whole days ending tonight, `back` weeks ago. */
export const week = (now: number, back: number) => lastDays(now, 7, back);
