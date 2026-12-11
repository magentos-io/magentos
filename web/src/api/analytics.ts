/**
 * The analytics service, through the API's `/analytics` route (docs/ANALYTICS.md).
 * The console works without it: every hook here answers `null` data when the
 * service is not deployed or refuses, and the screens leave its figures out.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import type { AlertList } from "@/gen/AlertList";
import type { LiveSnapshot } from "@/gen/LiveSnapshot";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import { follow } from "./attempts";
import { ApiError, api, request } from "./client";

const LIVE_EVENT = "io.magentos.analytics.live.v1";
/** Least time between two refreshes of the figures the live stream triggers. */
const REFRESH_MS = 10_000;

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

/**
 * Answers null only when the deployment runs no analytics service; any other
 * failure (unreachable, refused, bad query) is thrown so the screen can say why.
 */
async function unlessDisabled<T>(call: () => Promise<T>): Promise<T | null> {
  try {
    return await call();
  } catch (error) {
    if (error instanceof ApiError && error.code === "ANALYTICS_DISABLED") return null;
    throw error;
  }
}

/** Why an analytics call failed, in a sentence for the screen. */
export function describeFailure(error: unknown): string {
  if (error instanceof ApiError) {
    const status = error.status === null ? "" : `HTTP ${error.status} · `;
    return `${status}${error.code}: ${error.message}`;
  }
  return error instanceof Error ? error.message : String(error);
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
      unlessDisabled(() =>
        request<MetricResult>("POST", "/analytics/v1/query", { body: query, signal }),
      ),
    enabled,
    refetchInterval: 60_000,
    retry: false,
  });
}

/**
 * What is going on now, pushed by the analytics service whenever it changes
 * (`GET /analytics/v1/live`). New facts also refresh the other analytics
 * figures, at most every ten seconds; their 60-second polling stays as the
 * fallback when the stream is refused or the service is away.
 */
export function useAnalyticsLive(enabled = true) {
  const [snapshot, setSnapshot] = useState<LiveSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const client = useQueryClient();
  const seen = useRef<{ asOf: string | null; at: number }>({ asOf: null, at: 0 });
  useEffect(() => {
    if (!enabled) return;
    const abort = new AbortController();
    follow(
      "/analytics/v1/live",
      LIVE_EVENT,
      abort.signal,
      (data) => {
        const next = JSON.parse(data) as LiveSnapshot;
        setSnapshot(next);
        const asOf = next.freshness.as_of;
        const last = seen.current;
        if (last.asOf !== null && asOf !== last.asOf && Date.now() - last.at >= REFRESH_MS) {
          void client.invalidateQueries({ queryKey: ["analytics"] });
          seen.current = { asOf, at: Date.now() };
        } else if (last.asOf === null) {
          seen.current = { asOf, at: Date.now() };
        }
      },
      setError,
    );
    return () => abort.abort();
  }, [enabled, client]);
  return { snapshot, error };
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
