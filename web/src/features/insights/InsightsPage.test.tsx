// @vitest-environment jsdom
/**
 * Insights, as an operator watches it: the real page and the real hooks run
 * against a fake API whose live stream the test feeds, so what the analytics
 * service pushes shows without a reload, and a refused stream leaves the
 * weekly figures in place.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import type { LiveSnapshot } from "@/gen/LiveSnapshot";
import { InsightsPage } from "./InsightsPage";
import { validateInsightsSearch } from "./search-params";

const NOW = Date.parse("2026-12-10T10:00:00Z");

vi.mock("@/components/atelier/AtelierProvider", () => ({ useAtelier: () => ({ now: NOW }) }));
const ADA = "a0000000-0000-4000-8000-000000000001";
const BOB = "a0000000-0000-4000-8000-000000000002";
vi.mock("@/workspace/context", () => ({
  useWorkspace: () => ({
    projectId: null,
    agents: [
      { id: "a0000000-0000-4000-8000-000000000001", name: "Ada" },
      { id: "a0000000-0000-4000-8000-000000000002", name: "Bob" },
    ],
  }),
}));
vi.mock("@/api/queries", () => ({ useRepositories: () => ({ data: undefined }) }));

const TASK = "7f3a0000-0000-4000-8000-000000000001";

function snapshot(running: number, phase: "harness" | "checks"): LiveSnapshot {
  return {
    at: "2026-12-10T10:00:00Z",
    running: Array.from({ length: running }, (_, index) => ({
      task_id: index === 0 ? TASK : crypto.randomUUID(),
      lease_epoch: 1,
      project_id: null,
      repository_id: null,
      agent_id: null,
      harness: "claude-code",
      model: null,
      attempt: 1,
      claimed_at: "2026-12-10T09:56:00Z",
      last_renewed_at: "2026-12-10T09:59:30Z",
      silent: false,
      phase,
      phase_started_at: "2026-12-10T09:57:00Z",
      input_tokens: 40_000,
      output_tokens: 8_000,
      cost_usd: 0.42,
    })),
    running_total: running,
    queues: [],
    waiting_total: 3,
    slots: { hosts: 1, busy: running, idle: 2, stale: 0 },
    recent: [
      { minute: "2026-12-10T09:59:00Z", claimed: 1, ended: 2, integrated: 1, cost_usd: 1.5 },
    ],
    alerts: [],
    freshness: { as_of: "2026-12-10T09:59:59Z", lag_seconds: 0.8 },
  };
}

/** An analytics service behind the API, whose live stream `push` feeds. */
function fakeApi(live: "stream" | "refused") {
  const encoder = new TextEncoder();
  let feed: ReadableStreamDefaultController<Uint8Array> | null = null;
  const queries: unknown[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    switch (url.pathname) {
      case "/analytics/v1/query": {
        const body = JSON.parse(String(init?.body)) as {
          metrics: string[];
          group_by: string[];
        };
        queries.push(body);
        // A network answer takes time.
        await new Promise((resolve) => setTimeout(resolve, 20));
        const freshness = { as_of: "2026-12-10T09:59:59Z", lag_seconds: 0.8 };
        const metricColumns = body.metrics.map((name) => ({ kind: "metric", name }));
        const answer = (dimension: string, groups: [string, Record<string, number>][]) =>
          json({
            columns: [{ kind: "dimension", name: dimension }, ...metricColumns],
            rows: groups.map(([key, values]) => [
              key,
              ...body.metrics.map((m) => values[m] ?? null),
            ]),
            truncated: false,
            freshness,
          });
        if (body.group_by[0] === "agent") {
          return answer("agent", [
            [ADA, { "attempt.success_rate": 0.9, "attempt.ended": 20 }],
            [BOB, { "attempt.success_rate": 0.4, "attempt.ended": 10 }],
          ]);
        }
        if (body.group_by[0] === "outcome") {
          return answer("outcome", [
            ["integrated", { "attempt.ended": 20 }],
            ["expired", { "attempt.ended": 10 }],
          ]);
        }
        if (body.group_by[0] === "check") {
          return answer("check", [
            ["clippy", { "check.pass_rate": 0.5 }],
            ["fmt", { "check.pass_rate": 1 }],
          ]);
        }
        return json({
          columns: [
            { kind: "metric", name: "attempt.success_rate", unit: "ratio" },
            { kind: "metric", name: "change.throughput", unit: "count" },
          ],
          rows: [[0.75, 12]],
          truncated: false,
          freshness,
        });
      }
      case "/analytics/v1/alerts":
        return json({ rules: [] });
      case "/analytics/v1/live":
        if (live === "refused") {
          return json(
            { code: "FORBIDDEN", message: "this token may not follow", retryable: false },
            403,
          );
        }
        return new Response(
          new ReadableStream<Uint8Array>({
            start(controller) {
              feed = controller;
            },
          }),
          { status: 200, headers: { "Content-Type": "text/event-stream" } },
        );
      default:
        return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
  };
  const push = (data: LiveSnapshot) =>
    feed?.enqueue(
      encoder.encode(`event: io.magentos.analytics.live.v1\ndata: ${JSON.stringify(data)}\n\n`),
    );
  return { handler, push, queries, opened: () => feed !== null };
}

function renderInsights() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/insights",
    component: InsightsPage,
    validateSearch: validateInsightsSearch,
  });
  const tasks = createRoute({ getParentRoute: () => root, path: "/tasks", component: () => null });
  const task = createRoute({
    getParentRoute: () => root,
    path: "/tasks/$taskId",
    component: () => null,
  });
  const router = createRouter({
    routeTree: root.addChildren([page, task, tasks]),
    history: createMemoryHistory({ initialEntries: ["/insights"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("insights", () => {
  it("opens a figure to show who it comes from, the worst first, and why attempts fail", async () => {
    const api = fakeApi("refused");
    vi.stubGlobal("fetch", vi.fn(api.handler));
    renderInsights();

    fireEvent.click(
      await screen.findByRole("link", { name: /Attempt success: see the breakdown/ }),
    );

    const heading = await screen.findByRole("heading", { name: "Attempt success, by agent" });
    const section = heading.closest("section") as HTMLElement;
    const rows = await within(section).findAllByText(/^(Ada|Bob)$/);
    // Bob succeeds less: he comes first.
    expect(rows.map((row) => row.textContent)).toEqual(["Bob", "Ada"]);
    expect(within(section).getByText("40%")).toBeTruthy();
    expect(within(section).getByText("20 attempts")).toBeTruthy();
    // How attempts ended, and the check that fails.
    expect(await within(section).findByText("Lease expired")).toBeTruthy();
    expect(within(section).getByText("10 · 33%")).toBeTruthy();
    expect(within(section).getByText("clippy")).toBeTruthy();
    expect(within(section).queryByText("fmt")).toBeNull();

    // Cut by another dimension, then close it.
    fireEvent.click(within(section).getByRole("link", { name: "Harness" }));
    expect(
      await screen.findByRole("heading", { name: "Attempt success, by harness" }),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: /Attempt success: close the breakdown/ }));
    await vi.waitFor(() => expect(screen.queryByRole("heading", { name: /, by / })).toBeNull());
  });

  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("shows what the live stream pushes, as it pushes it", async () => {
    const api = fakeApi("stream");
    vi.stubGlobal("fetch", vi.fn(api.handler));
    renderInsights();

    expect(await screen.findByText("Connecting to the live view…")).toBeTruthy();
    // The weekly figures are there before any snapshot.
    expect(await screen.findByText("75%")).toBeTruthy();
    await vi.waitFor(() => expect(api.opened()).toBe(true));

    api.push(snapshot(1, "harness"));
    expect(await screen.findByText("Agent working")).toBeTruthy();
    expect(screen.getByText("TSK-7F3A")).toBeTruthy();
    expect(screen.getByText("48k tokens · $0.42")).toBeTruthy();
    expect(screen.getByText("Facts 0.8s behind the events")).toBeTruthy();
    expect(screen.getByText("1 claimed · 2 ended · 1 integrated")).toBeTruthy();
    const queriesBefore = api.queries.length;

    api.push(snapshot(2, "checks"));
    expect(await screen.findAllByText("Running checks")).toHaveLength(2);
    expect(screen.queryByText("Agent working")).toBeNull();
    expect(screen.getByText("2/4")).toBeTruthy();
    // Same facts: the weekly figures were not asked again.
    expect(api.queries.length).toBe(queriesBefore);
  });

  it("keeps the weekly figures when the live stream is refused", async () => {
    const api = fakeApi("refused");
    vi.stubGlobal("fetch", vi.fn(api.handler));
    renderInsights();

    expect(await screen.findByText("75%")).toBeTruthy();
    expect(
      await screen.findByText(
        "The live view is unavailable: this token may not follow. The figures below refresh every minute.",
      ),
    ).toBeTruthy();
  });

  it("says why analytics did not answer instead of hiding it", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              code: "ANALYTICS_UNAVAILABLE",
              message: "the analytics service is unavailable",
              retryable: true,
            }),
            { status: 503, headers: { "Content-Type": "application/json" } },
          ),
      ),
    );
    renderInsights();

    expect(await screen.findByText("Analytics did not answer")).toBeTruthy();
    expect(
      screen.getByText("HTTP 503 · ANALYTICS_UNAVAILABLE: the analytics service is unavailable"),
    ).toBeTruthy();
  });

  it("says no analytics when the deployment runs none", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ code: "ANALYTICS_DISABLED", message: "none", retryable: false }),
            { status: 404, headers: { "Content-Type": "application/json" } },
          ),
      ),
    );
    renderInsights();

    expect(await screen.findByText("No analytics here")).toBeTruthy();
  });
});
