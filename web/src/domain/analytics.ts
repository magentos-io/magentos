/**
 * What every screen that reads analytics shares: the window of time it asks
 * about, the project filter, a result read as groups, and how a figure moved.
 * Insights and the inventory ask the same service the same way.
 */
import type { Filter } from "@/gen/Filter";
import type { MetricResult } from "@/gen/MetricResult";

const DAY = 86_400_000;

/** The value of `metric` in the first row, or null when it was not measured. */
export function firstValue(result: MetricResult | null | undefined, metric: string): number | null {
  if (!result) return null;
  const column = result.columns.findIndex((candidate) => candidate.name === metric);
  const value = column < 0 ? null : result.rows[0]?.[column];
  return typeof value === "number" ? value : null;
}

/** Rows of `result` as records keyed by column name. */
export function records(result: MetricResult | null | undefined): Record<string, unknown>[] {
  if (!result) return [];
  return result.rows.map((row) =>
    Object.fromEntries(result.columns.map((column, index) => [column.name, row[index]])),
  );
}

export type TimeWindow = { from: string; to: string };

/**
 * `days` whole days ending tonight, `back` windows ago: stable for a day, so
 * the answer is cached and a refresh does not ask again.
 */
export function lastDays(now: number, days: number, back = 0): TimeWindow {
  const today = new Date(now);
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime();
  const to = tomorrow - back * days * DAY;
  return { from: new Date(to - days * DAY).toISOString(), to: new Date(to).toISOString() };
}

/** Narrows a query to a project; no project means everything the caller sees. */
export function projectFilter(projectId: string | null | undefined): Filter[] {
  return projectId ? [{ dimension: "project", op: "eq", values: [projectId] }] : [];
}

/** One group of a result: the value of its dimension and its metrics by name. */
export type Group = {
  key: string | null;
  values: Record<string, number | null>;
};

/** One group per row, the metrics of the row by name. */
export function groups(result: MetricResult | null | undefined, dimension: string): Group[] {
  return records(result).map((row) => ({
    key: typeof row[dimension] === "string" ? (row[dimension] as string) : null,
    values: Object.fromEntries(
      Object.entries(row)
        .filter(([name]) => name !== dimension)
        .map(([name, value]) => [name, typeof value === "number" ? value : null]),
    ),
  }));
}

/**
 * Groups cut by several dimensions, keyed by their values joined with `\u0000`
 * and the values themselves kept, for results grouped by more than one.
 */
export function groupsBy(
  result: MetricResult | null | undefined,
  dimensions: readonly string[],
): { keys: (string | null)[]; values: Record<string, number | null> }[] {
  return records(result).map((row) => ({
    keys: dimensions.map((dimension) =>
      typeof row[dimension] === "string" ? (row[dimension] as string) : null,
    ),
    values: Object.fromEntries(
      Object.entries(row)
        .filter(([name]) => !dimensions.includes(name))
        .map(([name, value]) => [name, typeof value === "number" ? value : null]),
    ),
  }));
}

/** How far a figure moved against its past, as a fraction; null when there is no basis. */
export function relativeChange(value: number | null, before: number | null): number | null {
  return value !== null && before !== null && before !== 0 ? (value - before) / before : null;
}

/** `part` over `whole`, null when nothing stands behind it. */
export function ratio(part: number | null | undefined, whole: number | null | undefined) {
  return part != null && whole ? part / whole : null;
}
