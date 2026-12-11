// @vitest-environment jsdom
/**
 * The Insights tab of a task: the real component and hooks run against a fake
 * analytics service that answers only for this task, so what shows is what was
 * asked for, beside the project's average; and a deployment without analytics
 * says so instead of showing zeros.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { TaskInsights } from "./TaskInsights";

const TASK = "7f3a0000-0000-4000-8000-000000000001";
const PROJECT = "9b000000-0000-4000-8000-000000000009";
const NOW = Date.parse("2026-12-10T10:00:00Z");

type Body = {
  metrics: string[];
  group_by: string[];
  filters: { dimension: string; values: string[] }[];
};

function fakeApi(enabled: boolean) {
  const queries: Body[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (!enabled) {
      return json({ code: "ANALYTICS_DISABLED", message: "no analytics", retryable: false }, 404);
    }
    const body = JSON.parse(String(init?.body)) as Body;
    queries.push(body);
    const freshness = { as_of: "2026-12-10T09:59:59Z", lag_seconds: 0.8 };
    const byTask = body.filters.some((filter) => filter.dimension === "task");
    const values: Record<string, number> = byTask
      ? {
          "attempt.started": 2,
          "attempt.ended": 2,
          "attempt.success_rate": 0.5,
          "attempt.duration_p50": 600,
          "usage.tokens": 200_000,
          "usage.cost": 4,
        }
      : {
          "attempt.started": 10,
          "attempt.duration_p50": 300,
          "usage.tokens": 500_000,
          "usage.cost": 5,
        };
    const group = body.group_by[0];
    const rows: Record<string, Record<string, number>> = group === "outcome"
      ? { integrated: { "attempt.ended": 1 }, expired: { "attempt.ended": 1 } }
      : group === "phase"
        ? { harness: { "phase.duration_p50": 540 } }
        : group === "check"
          ? { clippy: { "check.pass_rate": 0.5, "check.duration_p50": 30 } }
          : {};
    const columns = [
      ...(group ? [{ kind: "dimension", name: group }] : []),
      ...body.metrics.map((name) => ({ kind: "metric", name })),
    ];
    const table = group
      ? Object.entries(rows).map(([key, row]) => [key, ...body.metrics.map((m) => row[m] ?? null)])
      : [body.metrics.map((m) => values[m] ?? null)];
    return json({ columns, rows: table, truncated: false, freshness });
  };
  return { handler, queries };
}

function renderInsights() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <TaskInsights taskId={TASK} projectId={PROJECT} createdAt="2026-12-08T09:00:00Z" now={NOW} />
    </QueryClientProvider>,
  );
}

describe("task insights", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("shows this task's figures beside the project's, and where its time went", async () => {
    const api = fakeApi(true);
    vi.stubGlobal("fetch", vi.fn(api.handler));
    renderInsights();

    const attempts = await screen.findByLabelText("Attempts");
    expect(within(attempts).getByText("2")).toBeTruthy();
    expect(within(attempts).getByText("2 ended · 50% succeeded")).toBeTruthy();
    // 600 s against the project's 300 s.
    const typical = screen.getByLabelText("Typical attempt");
    expect(within(typical).getByText("10 min")).toBeTruthy();
    expect(within(typical).getByText(/project average 5 min/)).toBeTruthy();
    // $2 per attempt here, $0.50 across the project.
    const cost = screen.getByLabelText("Cost");
    expect(within(cost).getByText("$4.00")).toBeTruthy();
    expect(within(cost).getByText(/\$2\.00 per attempt · project average \$0\.50/)).toBeTruthy();
    expect(within(screen.getByLabelText("Lead time")).getByText("Not integrated yet")).toBeTruthy();

    expect(await screen.findByText("Lease expired")).toBeTruthy();
    expect(screen.getByText("Agent working")).toBeTruthy();
    expect(screen.getByText("9 min")).toBeTruthy();
    expect(screen.getByText("50% passed · 30 s")).toBeTruthy();
    // Every question about the task names it; the project's average does not.
    const asked = api.queries.filter((query) => query.filters.some((f) => f.dimension === "task"));
    expect(asked).toHaveLength(api.queries.length - 1);
    expect(asked.every((query) => query.filters[0]?.values[0] === TASK)).toBe(true);
  });

  it("says so when the deployment runs no analytics", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi(false).handler));
    renderInsights();
    expect(await screen.findByText(/which this deployment does not run/)).toBeTruthy();
  });
});
