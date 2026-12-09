// @vitest-environment jsdom
/**
 * The organization's home, walked as an operator does: its setup list opens
 * each step in a side panel, so creating a project with its repositories, or
 * registering more, happens without leaving the screen. The page, the real
 * workspace provider and the real queries run against a fake API that keeps
 * state, with a slow project list so a stale one would show.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { WorkspaceProvider } from "@/workspace/context";
import { OrganizationPage } from "./OrganizationPage";

vi.mock("@/api/live", () => ({
  startLive: () => {},
  stopLive: () => {},
  useLive: () => ({ status: "connecting", commits: [] }),
}));

const ORGANIZATION = {
  id: "11111111-1111-4111-8111-111111111111",
  mrn: "mrn:io.magentos:organization:11111111-1111-4111-8111-111111111111",
  name: "Acme",
  created_at: "2026-01-01T00:00:00Z",
};

type Row = { id: string; [k: string]: unknown };

/** An organization with an active GitHub connection that reaches two
 * repositories, and whatever projects and repositories the page creates. */
function fakeApi() {
  const projects: Row[] = [];
  const repositories: Row[] = [];
  const writes: { method: string; path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (method === "GET") {
      if (url.pathname === "/v1/me") {
        return json({
          principal: { kind: "operator" },
          server_version: "test",
          capabilities: ["io.magentos.catalog.manage", "io.magentos.agent.manage"],
        });
      }
      if (url.pathname === "/v1/organizations") {
        return json({ organizations: [ORGANIZATION], next_cursor: null });
      }
      if (url.pathname === "/v1/projects") {
        // Slow, so the list the page holds right after a creation is stale.
        const snapshot = [...projects];
        await new Promise((resolve) => setTimeout(resolve, 30));
        return json({ projects: snapshot, next_cursor: null });
      }
      if (url.pathname === "/v1/connections") {
        return json({
          connections: [
            {
              id: "c1",
              mrn: "mrn:io.magentos:connection:c1",
              owner: { owner_type: "organization", owner_id: ORGANIZATION.id },
              provider: "github",
              auth_method: "o_auth",
              provider_config: {},
              name: "github",
              status: "active",
              created_at: "2026-01-01T00:00:00Z",
            },
          ],
          next_cursor: null,
        });
      }
      if (url.pathname === "/v1/connections/c1/discover") {
        return json({
          items: ["api", "web"].map((name) => ({
            kind: "repository",
            target: `acme/${name}`,
            name,
            url: `https://github.com/acme/${name}`,
            default_ref: "main",
          })),
          next_cursor: null,
        });
      }
      if (url.pathname === "/v1/repositories") {
        const project = url.searchParams.get("project_id");
        return json({
          repositories: repositories.filter((repository) => repository.project_id === project),
          next_cursor: null,
        });
      }
      if (url.pathname === "/v1/tasks") return json({ tasks: [], next_after: null });
      if (url.pathname === "/v1/changes") return json({ changes: [], next_cursor: null });
      if (/^\/v1\/projects\/[^/]+\/agents$/.test(url.pathname)) {
        return json({ agents: [], next_cursor: null });
      }
      return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
    writes.push({ method, path: url.pathname, body });
    if (method === "POST" && url.pathname === "/v1/projects") {
      const id = crypto.randomUUID();
      const project = {
        id,
        mrn: `mrn:io.magentos:project:${id}`,
        name: body.name,
        owner: body.owner,
        max_lease_seconds: 900,
        created_at: "2026-01-01T00:00:00Z",
      };
      projects.push(project);
      return json(project, 201);
    }
    if (method === "POST" && url.pathname === "/v1/repositories") {
      const id = crypto.randomUUID();
      const repository = {
        id,
        mrn: `mrn:io.magentos:repository:${id}`,
        ...body,
        required_approvals: 1,
        merge_method: "squash",
        created_at: "2026-01-01T00:00:00Z",
      };
      repositories.push(repository);
      return json(repository, 201);
    }
    if (method === "PATCH" && url.pathname.startsWith("/v1/repositories/")) {
      const repository = repositories.find(({ id }) => url.pathname.endsWith(id));
      if (!repository) return json({ code: "NOT_FOUND", message: "", retryable: false }, 404);
      repository.required_approvals = body.required_approvals;
      repository.merge_method = body.merge_method;
      return json(repository);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, projects, repositories, writes };
}

function renderPage() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/organization",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <OrganizationPage />
      </WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([page]),
    history: createMemoryHistory({ initialEntries: ["/organization"] }),
  });
  render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}

describe("organization home", () => {
  let api: ReturnType<typeof fakeApi>;
  beforeEach(() => {
    sessionStorage.clear();
    localStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
    api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("creates a project with its repositories from the setup list, on this screen", async () => {
    const user = userEvent.setup();
    const router = renderPage();

    await user.click(await screen.findByRole("button", { name: "Create a project" }));
    const panel = await screen.findByRole("dialog", { name: "New project in Acme" });
    await user.type(within(panel).getByLabelText("Project name"), "Payments");
    await user.click(await within(panel).findByRole("checkbox", { name: /acme\/api/ }));
    await user.click(within(panel).getByRole("button", { name: "More approvals" }));
    await user.click(within(panel).getByRole("button", { name: "Create project and register 1" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.pathname).toBe("/organization");
    const project = api.projects[0];
    expect(project).toMatchObject({
      name: "Payments",
      owner: { owner_type: "organization", owner_id: ORGANIZATION.id },
    });
    expect(api.repositories).toEqual([
      expect.objectContaining({
        project_id: project?.id,
        name: "api",
        git_remote_url: "https://github.com/acme/api.git",
        connection_id: "c1",
        required_approvals: 2,
      }),
    ]);
    // The new project shows once the slow list answers, and the step is done.
    const table = await screen.findByRole("table");
    expect(await within(table).findByRole("button", { name: "Payments" })).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Register a repository" })).toBeNull(),
    );
  });

  it("enrolls an agent in a side panel, the repository step done", async () => {
    const user = userEvent.setup();
    api.projects.push({
      id: "p1",
      mrn: "mrn:io.magentos:project:p1",
      name: "Payments",
      owner: { owner_type: "organization", owner_id: ORGANIZATION.id },
      max_lease_seconds: 900,
      created_at: "2026-01-01T00:00:00Z",
    });
    api.repositories.push({
      id: "r1",
      project_id: "p1",
      name: "api",
      git_remote_url: "https://github.com/acme/api.git",
      required_approvals: 1,
      merge_method: "squash",
    });
    const router = renderPage();

    await user.click(await screen.findByRole("button", { name: "Enroll an agent" }));
    const panel = await screen.findByRole("dialog", { name: "Enroll an agent" });
    expect(within(panel).getByLabelText("Project")).toHaveProperty("value", "p1");
    expect(router.state.location.pathname).toBe("/organization");
    // Its repository registered, the project has no repository step to open.
    expect(screen.queryByRole("button", { name: "Register a repository" })).toBeNull();
  });
});
