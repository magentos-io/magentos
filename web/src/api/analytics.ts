/**
 * The analytics service, through the API's `/analytics` route (docs/ANALYTICS.md).
 * The console works without it: every hook here answers `null` data when the
 * service is not deployed or refuses, and the screens leave its figures out.
 */
import { useQuery } from "@tanstack/react-query";
import type { AlertList } from "@/gen/AlertList";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import { api, request } from "./client";

export const analyticsKeys = {
  alerts: ["analytics", "alerts"] as const,
  query: (query: MetricQuery) => ["analytics", "query", JSON.stringify(query)] as const,
};

/** Answers null instead of failing: the service is optional. */
async function optional<T>(call: () => Promise<T>): Promise<T | null> {
  try {
    return await call();
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    return null;
  }
}

/** The alert rules the caller may see, and where each stands. */
export function useAlerts(enabled = true) {
  return useQuery({
    queryKey: analyticsKeys.alerts,
    queryFn: ({ signal }) =>
      optional(() => api.get<AlertList>("/analytics/v1/alerts", undefined, signal)),
    enabled,
    refetchInterval: 60_000,
    retry: false,
  });
}

/** Metrics by dimensions over time; a read, though it is a POST. */
export function useMetrics(query: MetricQuery, enabled = true) {
  return useQuery({
    queryKey: analyticsKeys.query(query),
    queryFn: ({ signal }) =>
      optional(() => request<MetricResult>("POST", "/analytics/v1/query", { body: query, signal })),
    enabled,
    refetchInterval: 60_000,
    retry: false,
  });
}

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
