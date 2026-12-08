// @vitest-environment jsdom
/**
 * The sidebar, used as an operator does: the real workspace provider and
 * queries against a fake API, on a router whose pages are empty, so what
 * changes is what the navigation shows.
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
import { WorkspaceProvider } from "@/workspace/context";
import { Sidebar } from "./Sidebar";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "0198a000-0000-7000-8000-000000000001";
const project = (id: string, name: string) => ({
  id,
  mrn: `mrn:io.magentos:project:${id}`,
  name,
  created_at: "2026-01-01T00:00:00Z",
  max_lease_seconds: 900,
  owner: { owner_type: "organization", owner_id: ORGANIZATION },
});

function fakeApi() {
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
            "io.magentos.delivery.manage",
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
          projects: [
            project("0198a000-0000-7000-8000-00000000000a", "web"),
            project("0198a000-0000-7000-8000-00000000000b", "api"),
          ],
          next_cursor: null,
        });
      case "/v1/dead-letters":
        return json({ dead_letters: [{ id: 1 }, { id: 2 }] });
      default:
        if (url.pathname.endsWith("/agents")) return json({ agents: [], next_cursor: null });
        return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
  };
}

function Shell() {
  const location = useRouterState({ select: (state) => state.location });
  return (
    <WorkspaceProvider fallback={() => <p>loading</p>}>
      <Sidebar collapsed={false} pathname={location.pathname} hash={location.hash} tasks={[]} />
      <Outlet />
    </WorkspaceProvider>
  );
}

function renderAt(path: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute({ component: Shell });
  const paths = ["/", "/tasks", "/graph", "/changes", "/project", "/organization", "/log"];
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

const nav = () => screen.findByRole("navigation", { name: "Primary" });

describe("sidebar", () => {
  beforeEach(() => {
    localStorage.clear();
    setToken("test-token");
    vi.stubGlobal("fetch", vi.fn(fakeApi()));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("groups the pages by scope and keeps sub-menus folded away from their page", async () => {
    renderAt("/");
    const sidebar = await nav();
    for (const title of ["Project", "Organization", "Operations"]) {
      expect(within(sidebar).getByRole("button", { name: title })).toBeTruthy();
    }
    expect(within(sidebar).getByRole("link", { name: /Overview/, current: "page" })).toBeTruthy();
    expect(within(sidebar).queryByRole("link", { name: /Graph/ })).toBeNull();
    // Two dead letters: a count, not the hotkey.
    expect(
      (await within(sidebar).findByRole("link", { name: /Dead letters/ })).textContent,
    ).toContain("2");
  });

  it("unfolds Tasks on the graph and marks it", async () => {
    renderAt("/graph");
    const sidebar = await nav();
    expect(
      await within(sidebar).findByRole("link", { name: /Graph/, current: "page" }),
    ).toBeTruthy();
    expect(within(sidebar).getByRole("link", { name: /Tasks/ }).getAttribute("aria-current")).toBe(
      null,
    );
  });

  it("marks the settings section the URL names", async () => {
    renderAt("/project#repositories");
    const sidebar = await nav();
    expect(
      await within(sidebar).findByRole("link", { name: "Repositories", current: "page" }),
    ).toBeTruthy();
    expect(
      within(sidebar)
        .getByRole("link", { name: /^Settings/ })
        .getAttribute("aria-current"),
    ).toBe(null);
  });

  it.each([
    ["/", /Overview/],
    ["/tasks", /Tasks/],
    ["/project", /^Settings/],
    ["/project#tags", /Tags/],
    ["/log", /Change log/],
  ])("marks one entry only on %s", async (path, name) => {
    renderAt(path);
    const sidebar = await nav();
    await within(sidebar).findByRole("link", { name, current: "page" });
    const marked = within(sidebar)
      .getAllByRole("link")
      .filter((link) => link.getAttribute("aria-current") === "page");
    expect(marked).toHaveLength(1);
  });

  it("unfolds a sub-menu on request, and keeps a folded section folded", async () => {
    const user = userEvent.setup();
    renderAt("/");
    const sidebar = await nav();
    await user.click(within(sidebar).getByRole("button", { name: "Unfold Tasks" }));
    expect(within(sidebar).getByRole("link", { name: /Graph/ })).toBeTruthy();

    await user.click(within(sidebar).getByRole("button", { name: "Operations" }));
    expect(within(sidebar).queryByRole("link", { name: /Change log/ })).toBeNull();

    cleanup();
    renderAt("/");
    const again = await nav();
    expect(within(again).queryByRole("link", { name: /Change log/ })).toBeNull();
    expect(within(again).getByRole("link", { name: /Graph/ })).toBeTruthy();
  });

  it("switches the project from the Project section", async () => {
    const user = userEvent.setup();
    renderAt("/");
    const sidebar = await nav();
    await user.click(await within(sidebar).findByRole("button", { name: "Project: web" }));
    await user.click(await screen.findByRole("menuitem", { name: /api/ }));
    expect(await within(sidebar).findByRole("button", { name: "Project: api" })).toBeTruthy();
  });
});
