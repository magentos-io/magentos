// @vitest-environment jsdom
/**
 * The sidebar, used as an operator does: the real workspace and Atelier
 * providers and queries against a fake API, on a router whose pages are
 * empty, so what changes is what the navigation shows.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
  useRouterState,
} from "@tanstack/react-router";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { prefsStore } from "@/app/prefs-store";
import { AtelierProvider } from "@/components/atelier/AtelierProvider";
import { EMPTY_PREFS } from "@/domain/layout-prefs";
import { WorkspaceProvider } from "@/workspace/context";
import { Sidebar } from "./Sidebar";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "0198a000-0000-7000-8000-000000000001";
const WEB = "0198a000-0000-7000-8000-00000000000a";
const project = (id: string, name: string) => ({
  id,
  mrn: `mrn:io.magentos:project:${id}`,
  name,
  created_at: "2026-01-01T00:00:00Z",
  max_lease_seconds: 900,
  owner: { owner_type: "organization", owner_id: ORGANIZATION },
});
const task = (id: string, status: string) => ({
  id,
  project_id: WEB,
  title: `Task ${id}`,
  status,
  priority: 0,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  lease: null,
});

function fakeApi({ analytics }: { analytics: boolean }) {
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  return async (input: RequestInfo | URL) => {
    const url = new URL(String(input), "http://localhost");
    switch (url.pathname) {
      case "/v1/me":
        return json({
          principal: { kind: "operator" },
          server_version: "test",
          capabilities: [
            "io.magentos.catalog.manage",
            "io.magentos.agent.manage",
            "io.magentos.log.read",
          ],
        });
      case "/v1/organizations":
        return json({
          organizations: [
            {
              id: ORGANIZATION,
              mrn: `mrn:io.magentos:organization:${ORGANIZATION}`,
              name: "Acme",
              created_at: "2026-01-01T00:00:00Z",
            },
          ],
          next_cursor: null,
        });
      case "/v1/projects":
        return json({
          projects: [project(WEB, "web"), project("0198a000-0000-7000-8000-00000000000b", "api")],
          next_cursor: null,
        });
      case "/v1/tasks":
        return json({
          tasks:
            url.searchParams.get("project_id") === WEB
              ? [task("t1", "ready"), task("t2", "running"), task("t3", "completed")]
              : [],
        });
      case "/v1/changes":
        return json({ changes: [] });
      case "/analytics/v1/alerts":
        return analytics
          ? json({
              rules: [
                { name: "attempts.failing", description: "", state: { firing: true } },
                { name: "queue.long", description: "", state: { firing: false } },
              ],
            })
          : json({ code: "NOT_FOUND", message: "no analytics", retryable: false }, 404);
      default:
        if (url.pathname.endsWith("/agents")) return json({ agents: [], next_cursor: null });
        return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
  };
}

function Shell() {
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  return (
    <WorkspaceProvider fallback={() => <p>loading</p>}>
      <AtelierProvider>
        <Sidebar pathname={pathname} />
        <Outlet />
      </AtelierProvider>
    </WorkspaceProvider>
  );
}

function renderAt(path: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute({ component: Shell });
  const paths = ["/", "/tasks", "/reviews", "/capacity", "/agents", "/insights", "/graph"];
  const router = createRouter({
    routeTree: root.addChildren(
      paths.map((pagePath) =>
        createRoute({ getParentRoute: () => root, path: pagePath, component: () => null }),
      ),
    ),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

const nav = () => screen.findByRole("navigation", { name: "Main" });

describe("sidebar", () => {
  beforeEach(() => {
    localStorage.clear();
    // The preferences live in a store of their own: start each test from none.
    prefsStore.set(EMPTY_PREFS);
    setToken("test-token");
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("lists the screens the caller may open, in order", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    renderAt("/");
    const sidebar = await nav();
    const names = within(sidebar)
      .getAllByRole("link")
      .map((link) => link.textContent?.replace(/\d+$/, ""));
    // No Discussions: this operator may not watch attempts. Activity is folded.
    expect(names).toEqual([
      "Atelier",
      "Tasks",
      "Reviews",
      "Agents",
      "Insights",
      "Skills and guardrails",
      "Project settings",
      "Members and roles",
      "Connections",
      "Organization profile",
    ]);
    expect(within(sidebar).getByRole("link", { name: /Atelier/, current: "page" })).toBeTruthy();
  });

  it("counts the open tasks and the firing alerts", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    renderAt("/");
    const sidebar = await nav();
    expect(await within(sidebar).findByTitle("2 open")).toBeTruthy();
    expect(await within(sidebar).findByTitle("1 alert firing")).toBeTruthy();
  });

  it("shows no alert count without analytics", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: false })));
    renderAt("/");
    const sidebar = await nav();
    await within(sidebar).findByTitle("2 open");
    expect(within(sidebar).queryByTitle(/alert/)).toBeNull();
  });

  it.each([
    ["/", /Atelier/],
    ["/reviews", /Reviews/],
    ["/capacity", /Agents/],
    // A tab belongs to its entry.
    ["/agents", /Agents/],
    // A page of a folded section opens it.
    ["/graph", /Task graph/],
  ])("marks one entry only on %s", async (path, name) => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    renderAt(path);
    await nav();
    const marked = await screen.findAllByRole("link", { current: "page" });
    expect(marked).toHaveLength(1);
    expect(marked[0]?.textContent).toMatch(name);
  });

  it("folds a section and remembers it", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    const user = userEvent.setup();
    renderAt("/");
    const sidebar = await nav();
    expect(within(sidebar).queryByRole("link", { name: /Task graph/ })).toBeNull();
    await user.click(within(sidebar).getByRole("button", { name: /Activity/ }));
    expect(within(sidebar).getByRole("link", { name: /Task graph/ })).toBeTruthy();
    await user.click(within(sidebar).getByRole("button", { name: /Organization/ }));
    expect(within(sidebar).queryByRole("link", { name: /Connections/ })).toBeNull();
    expect(JSON.parse(localStorage.getItem("magentos.layout") ?? "{}").folded).toEqual([
      "organization",
    ]);
  });

  it("switches the project from the switcher", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    const user = userEvent.setup();
    renderAt("/");
    await user.click(await screen.findByRole("button", { name: /project web/ }));
    await user.click(await screen.findByRole("button", { name: /^api/ }));
    expect(await screen.findByRole("button", { name: /project api/ })).toBeTruthy();
  });
});
