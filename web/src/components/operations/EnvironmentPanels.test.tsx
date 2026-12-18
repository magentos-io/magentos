// @vitest-environment jsdom
/**
 * The history, proposals, and sync views, walked as an operator does against a
 * fake API that keeps state.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { WorkspaceProvider } from "@/workspace/context";
import { EnvironmentChanges } from "./EnvironmentChanges";
import { EnvironmentHistory } from "./EnvironmentHistory";
import { SyncLinks } from "./SyncLinks";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const NOW = "2026-12-18T10:00:00Z";

function fakeApi() {
  const writes: { method: string; path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const change = {
    id: "c1",
    environment: "test",
    scope: { kind: "project", id: "p1" },
    task_id: "t1",
    agent_id: "a1",
    kind: "set_variable",
    name: "RUST_LOG",
    value: "trace",
    exposure: "harness",
    note: "the failing test needs it",
    status: "pending",
    created_at: NOW,
    decided_at: null,
  };
  const link = {
    id: "l1",
    scope: { kind: "project", id: "p1" },
    environment: "test",
    connection_id: "k1",
    repository: "acme/app",
    remote_environment: null,
    direction: "push",
    prune: false,
    last_run_at: null,
    last_status: null,
    last_error: null,
    created_at: NOW,
  };
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (method === "GET") {
      switch (url.pathname) {
        case "/v1/me":
          return json({
            principal: { kind: "operator" },
            server_version: "test",
            capabilities: ["io.magentos.environment.manage"],
          });
        case "/v1/projects/p1/environments/test/history":
          return json({
            revisions: [
              { revision: 3, variables: 2, secrets: 0, created_at: NOW },
              { revision: 2, variables: 1, secrets: 0, created_at: NOW },
            ],
          });
        case "/v1/projects/p1/environment-changes":
          return json({ changes: [change] });
        case "/v1/projects/p1/sync-links":
          return json({ links: [link] });
        case "/v1/projects/p1/environments":
          return json({ environments: [] });
        case "/v1/connections":
          return json({ connections: [], next_cursor: null });
        default:
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    writes.push({ method, path: url.pathname, body });
    if (url.pathname.endsWith("/plan")) {
      return json({
        variables: [{ name: "FRESH", action: "create", value: "1" }],
        secrets: [{ name: "API_KEY", action: "put", value: null }],
      });
    }
    return json({});
  };
  return { handler, writes };
}

function renderIn(node: React.ReactNode) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <WorkspaceProvider fallback={() => <p>loading</p>}>{node}</WorkspaceProvider>
    </QueryClientProvider>,
  );
}

describe("environment panels", () => {
  let api: ReturnType<typeof fakeApi>;
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("lists the revisions and asks before rolling back", async () => {
    const user = userEvent.setup();
    renderIn(<EnvironmentHistory scope="projects" ownerId="p1" name="test" />);

    expect(await screen.findByText("r3")).toBeTruthy();
    // The current revision offers no rollback; an earlier one does.
    const rollbacks = await screen.findAllByRole("button", { name: "Roll back" });
    expect(rollbacks).toHaveLength(1);
    await user.click(rollbacks[0] as HTMLElement);
    expect(api.writes).toHaveLength(0);

    await user.click(await screen.findByRole("button", { name: "Roll back", hidden: false }));
    await waitFor(() => expect(api.writes.length).toBeGreaterThan(0));
    expect(api.writes[0]).toMatchObject({
      method: "POST",
      path: "/v1/projects/p1/environments/test/rollback",
      body: { revision: 2 },
    });
  });

  it("shows what agents proposed and applies nothing until approved", async () => {
    const user = userEvent.setup();
    renderIn(<EnvironmentChanges scope="projects" ownerId="p1" />);

    expect(await screen.findByText(/set RUST_LOG = trace/)).toBeTruthy();
    expect(screen.getByText(/the failing test needs it/)).toBeTruthy();
    expect(api.writes).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(api.writes).toHaveLength(1));
    expect(api.writes[0]).toMatchObject({
      method: "POST",
      path: "/v1/environment-changes/c1/approve",
    });
  });

  it("plans a sync without changing anything and shows secrets by name only", async () => {
    const user = userEvent.setup();
    renderIn(<SyncLinks scope="projects" ownerId="p1" />);

    expect(await screen.findByText(/acme\/app/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Plan" }));

    expect(await screen.findByText(/create variable FRESH = 1/)).toBeTruthy();
    const secret = screen.getByText(/put secret API_KEY/);
    expect(secret.textContent).not.toContain("=");
    expect(api.writes.every((write) => write.path.endsWith("/plan"))).toBe(true);
  });
});
