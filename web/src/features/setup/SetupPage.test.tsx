// @vitest-environment jsdom
/**
 * The setup wizard, walked as an operator does: the page, the real workspace
 * provider and the real queries run against a fake API that keeps state, so
 * what a step creates is what the next list answers.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { WorkspaceProvider } from "@/workspace/context";
import { SetupPage } from "./SetupPage";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

type Created = { id: string; mrn: string; name: string; created_at: string; [k: string]: unknown };

/** An API with an organization list and a project list, and nothing else. */
function fakeApi() {
  const organizations: Created[] = [];
  const projects: Created[] = [];
  const posts: { path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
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
            capabilities: ["io.magentos.catalog.manage", "io.magentos.agent.manage"],
          });
        case "/v1/organizations": {
          // A network answer takes time: right after a creation, the list the
          // page holds is stale until this one arrives.
          const snapshot = [...organizations];
          await new Promise((resolve) => setTimeout(resolve, 30));
          return json({ organizations: snapshot, next_cursor: null });
        }
        case "/v1/projects":
          return json({ projects, next_cursor: null });
        case "/v1/connections":
          return json({ connections: [], next_cursor: null });
        case "/v1/agents":
        case `/v1/projects/${projects[0]?.id}/agents`:
          return json({ agents: [], next_cursor: null });
        default:
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    posts.push({ path: url.pathname, body });
    const make = (kind: "organization" | "project"): Created => {
      const id = crypto.randomUUID();
      return {
        id,
        mrn: `mrn:io.magentos:${kind}:${id}`,
        name: body.name,
        created_at: "2026-01-01T00:00:00Z",
        ...(kind === "project" ? { owner: body.owner, max_lease_seconds: 900 } : {}),
      };
    };
    if (url.pathname === "/v1/organizations") {
      const created = make("organization");
      organizations.push(created);
      return json(created, 201);
    }
    if (url.pathname === "/v1/projects") {
      const created = make("project");
      projects.push(created);
      return json(created, 201);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, organizations, projects, posts };
}

function renderWizard() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/setup",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <SetupPage />
      </WorkspaceProvider>
    ),
  });
  const other = createRoute({
    getParentRoute: () => root,
    path: "/organization",
    component: () => null,
  });
  const router = createRouter({
    routeTree: root.addChildren([page, other]),
    history: createMemoryHistory({ initialEntries: ["/setup"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("setup wizard", () => {
  let api: ReturnType<typeof fakeApi>;
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    // jsdom does not implement it, and the router calls it on navigation.
    vi.stubGlobal("scrollTo", () => {});
    api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("moves to the connection step after creating the organization, and stays there", async () => {
    const user = userEvent.setup();
    renderWizard();

    await user.type(await screen.findByLabelText("Organization name"), "Acme");
    await user.click(screen.getByRole("button", { name: "Create organization" }));

    expect(
      await screen.findByRole("heading", { name: "Connect where your code lives" }),
    ).toBeTruthy();
    expect(api.posts).toHaveLength(1);
    // The list refetches after the creation; the wizard must not start over.
    await waitFor(() => expect(api.organizations).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(screen.getByRole("heading", { name: "Connect where your code lives" })).toBeTruthy();
    expect(screen.getByText("Step 2 of 4")).toBeTruthy();
  });

  it("creates the project from the project step and reaches the agent step", async () => {
    const user = userEvent.setup();
    renderWizard();

    await user.type(await screen.findByLabelText("Organization name"), "Acme");
    await user.click(screen.getByRole("button", { name: "Create organization" }));
    await user.click(await screen.findByRole("button", { name: "Continue without" }));
    await user.type(await screen.findByLabelText("Project name"), "Payments");
    await user.click(screen.getByRole("button", { name: "Create project" }));

    expect(await screen.findByRole("heading", { name: "Enroll an agent" })).toBeTruthy();
    const project = api.posts.find(({ path }) => path === "/v1/projects");
    expect(project?.body).toMatchObject({
      name: "Payments",
      owner: { owner_type: "organization", owner_id: api.organizations[0]?.id },
    });
  });
});
