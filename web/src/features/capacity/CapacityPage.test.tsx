// @vitest-environment jsdom
/**
 * Capacity, used as an operator does: the real workspace and Atelier providers
 * against a fake API that keeps the placement policy, so applying a strategy
 * shows the version the API answers.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { AtelierProvider } from "@/components/atelier/AtelierProvider";
import { WorkspaceProvider } from "@/workspace/context";
import { CapacityPage } from "./CapacityPage";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "0198a000-0000-7000-8000-000000000001";
const PROJECT = "0198a000-0000-7000-8000-00000000000a";
const agent = (id: string, name: string) => ({
  id,
  mrn: `mrn:io.magentos:agent:${id}`,
  project_id: PROJECT,
  name,
  harness: "claude-code",
  model: "opus",
  created_at: "2026-01-01T00:00:00Z",
  disabled_at: null,
  host_id: "laptop",
});
const DEFAULTS = {
  strategy: "balanced",
  weights: null,
  reservation_window_seconds: 300,
  switch_margin: 0.1,
  aging: null,
  exploration: 0,
  rules: [],
};

type Call = { method: string; path: string; body: unknown; key: string | null };

function fakeApi(calls: Call[]) {
  let policy = { version: 0, policy: DEFAULTS, defined_at: null as string | null };
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  return async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    const key = new Headers(init?.headers).get("Idempotency-Key");
    calls.push({ method, path: url.pathname, body, key });
    switch (`${method} ${url.pathname}`) {
      case "GET /v1/me":
        return json({
          principal: { kind: "operator" },
          server_version: "test",
          capabilities: ["io.magentos.catalog.manage", "io.magentos.agent.manage"],
        });
      case "GET /v1/organizations":
        return json({
          organizations: [{ id: ORGANIZATION, mrn: "", name: "Acme", created_at: "" }],
          next_cursor: null,
        });
      case "GET /v1/projects":
        return json({
          projects: [
            {
              id: PROJECT,
              mrn: "",
              name: "web",
              created_at: "",
              max_lease_seconds: 900,
              owner: { owner_type: "organization", owner_id: ORGANIZATION },
            },
          ],
          next_cursor: null,
        });
      case `GET /v1/projects/${PROJECT}/agents`:
        return json({ agents: [agent("a1", "web-1"), agent("a2", "web-2")], next_cursor: null });
      case "GET /v1/tasks":
        return json({ tasks: [] });
      case "GET /v1/changes":
        return json({ changes: [] });
      case "GET /v1/runner-hosts":
        return json({
          hosts: [
            {
              id: "laptop",
              owner: { kind: "user" },
              name: "Marc's laptop",
              hardware: { cpu: "8 cores" },
              capacity: {},
              software: {},
              offer: {},
              agents: ["a1", "a2"],
              registered_at: new Date().toISOString(),
              reported_at: new Date().toISOString(),
              availability: {
                reported_at: new Date().toISOString(),
                slots: [
                  { agent_id: "a1", task_id: "t1", busy_until: null },
                  { agent_id: "a2", task_id: null, busy_until: null },
                ],
                free_capacity: { memory: "6gib" },
                warm_repositories: ["r1"],
                load: { cpu_percent: 42, memory_percent: 71 },
              },
            },
          ],
        });
      case `GET /v1/projects/${PROJECT}/placement-policy`:
        return json({ project_id: PROJECT, defined_by: null, ...policy });
      case `PUT /v1/projects/${PROJECT}/placement-policy`:
        policy = {
          version: policy.version + 1,
          policy: body,
          defined_at: new Date().toISOString(),
        };
        return json({ project_id: PROJECT, defined_by: null, ...policy });
      case `POST /v1/projects/${PROJECT}/placement/simulate`: {
        const spread = body?.policy?.strategy === "spread";
        return json({
          policy_version: null,
          placements: spread
            ? [
                {
                  task_id: "t2",
                  agent_id: "a2",
                  host_id: "laptop",
                  effective_priority: 0,
                  cost: { start_delay: 2, cold_start: 0, failure: 0, load: 0, cost: 0, rules: 0 },
                },
              ]
            : [],
          waiting: spread ? [] : ["t2"],
          estimated: true,
        });
      }
      case "POST /analytics/v1/query":
        return json({
          columns: [
            { name: "harness", kind: "dimension" },
            { name: "model", kind: "dimension" },
            { name: "usage.tokens", kind: "metric" },
            { name: "usage.cost", kind: "metric" },
          ],
          rows: [["claude-code", "opus", 1_840_000, 12.5]],
          truncated: false,
          freshness: {},
        });
      default:
        return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
  };
}

function renderCapacity() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute({
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <AtelierProvider>
          <Outlet />
        </AtelierProvider>
      </WorkspaceProvider>
    ),
  });
  const page = (path: string, component: () => null | React.JSX.Element) =>
    createRoute({ getParentRoute: () => root, path, component });
  const router = createRouter({
    routeTree: root.addChildren([
      page("/capacity", CapacityPage),
      page("/agents", () => null),
      page("/secrets", () => null),
    ]),
    history: createMemoryHistory({ initialEntries: ["/capacity"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("capacity", () => {
  let calls: Call[];
  beforeEach(() => {
    localStorage.clear();
    setToken("test-token");
    calls = [];
    vi.stubGlobal("fetch", vi.fn(fakeApi(calls)));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("groups the agents by model account, with the month's usage", async () => {
    renderCapacity();
    const account = (await screen.findByRole("heading", { name: "claude-code" })).closest(
      "article",
    ) as HTMLElement;
    expect(within(account).getByText("opus")).toBeTruthy();
    expect(await within(account).findByText("1.8M")).toBeTruthy();
    expect(within(account).getByText("$12.50")).toBeTruthy();
    expect(within(account).getByText("web-1")).toBeTruthy();
  });

  it("shows each machine's load and slots", async () => {
    renderCapacity();
    const machine = (await screen.findByRole("heading", { name: "Marc's laptop" })).closest(
      "article",
    ) as HTMLElement;
    expect(within(machine).getByText("Online")).toBeTruthy();
    expect(within(machine).getByText("42%")).toBeTruthy();
    expect(within(machine).getByText("71%")).toBeTruthy();
    expect(within(machine).getByTitle("Working")).toBeTruthy();
    expect(within(machine).getByTitle("Free")).toBeTruthy();
    expect(within(machine).getByText(/1 repository already cloned/)).toBeTruthy();
  });

  it("simulates a strategy, then applies it with an idempotency key", async () => {
    const user = userEvent.setup();
    renderCapacity();
    expect(await screen.findByText(/No task would start now · 1 would wait/)).toBeTruthy();
    const apply = screen.getByRole("button", { name: "Apply" });
    expect(apply.hasAttribute("disabled")).toBe(true);

    await user.click(screen.getByRole("button", { name: "Spread" }));
    expect(
      await screen.findByText(/1 task would start now on 1 machine, 2.0 min start on average/),
    ).toBeTruthy();
    await user.click(apply);

    expect(await screen.findByText(/Policy v1 · Spread/)).toBeTruthy();
    const put = calls.find((call) => call.method === "PUT");
    expect(put?.body).toMatchObject({ strategy: "spread", weights: null });
    expect(put?.key).toMatch(/^web-io\.magentos\.project\.placement\.set-/);
  });
});
