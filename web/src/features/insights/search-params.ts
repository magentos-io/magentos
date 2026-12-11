import { BREAKDOWNS, type Breakdown, KPI_KEYS, type KpiKey } from "./kpis";

/** What `/insights` keeps in its URL: the figure opened and how it is cut. */
export type InsightsSearch = { kpi?: KpiKey; by?: Breakdown };

const oneOf =
  <T extends string>(values: readonly T[]) =>
  (value: unknown): T | undefined =>
    values.includes(value as T) ? (value as T) : undefined;

export const validateInsightsSearch = (search: Record<string, unknown>): InsightsSearch => ({
  kpi: oneOf<KpiKey>(KPI_KEYS)(search.kpi),
  by: oneOf<Breakdown>(BREAKDOWNS)(search.by),
});
