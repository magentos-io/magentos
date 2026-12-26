// @vitest-environment jsdom
/**
 * A task created with a flow: the panel offers the person's default flow,
 * creates the task, then starts the flow on it, each under its own key.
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
import { NewTaskPanel } from "./NewTaskPanel";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const PROJECT = "11111111-1111-4111-8111-111111111111";
const REPOSITORY = "22222222-2222-4222-8222-222222222222";
const TASK = "33333333-3333-4333-8333-333333333333";
const SHA = "a".repeat(40);

function fakeApi() {
  const posts: { path: string; body: unknown; key: string | null }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    if ((init?.method ?? "GET") === "GET") {
      switch (url.pathname) {
        case "/v1/me":
          return json({
            principal: { kind: "operator" },
            server_version: "test",
            capabilities: ["io.magentos.task.create"],
          });
        case "/v1/organizations":
          return json({ organizations: [], next_cursor: null });
        case "/v1/projects":
          return json({
            projects: [
              {
                id: PROJECT,
                mrn: `mrn:io.magentos:project:${PROJECT}`,
                name: "shop",
                owner: { kind: "user", user_id: "u" },
                max_lease_seconds: 900,
                created_at: "2026-01-01T00:00:00Z",
              },
            ],
            next_cursor: null,
          });
        case "/v1/repositories":
          return json({
            repositories: [{ id: REPOSITORY, name: "shop-api", project_id: PROJECT }],
            next_cursor: null,
          });
        case `/v1/repositories/${REPOSITORY}/head`:
          return json({
            repository_id: REPOSITORY,
            ref: "refs/heads/main",
            sha: SHA,
            connection_id: "c",
            target: "acme/shop",
          });
        case "/v1/tasks":
          return json({ tasks: [], next_after: null });
        case "/v1/documents/flow":
          return json([]);
        case "/v1/me/preferences":
          return json({
            key: { kind: "preferences", scope: { scope: "user", id: "u" }, name: "default" },
            revision: 1,
            status: "approved",
            enforced: false,
            content_hash: "h",
            document: { default_flow: "design-plan-build" },
            updated_by: null,
            updated_at: null,
          });
        default:
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    posts.push({
      path: url.pathname,
      body,
      key: new Headers(init?.headers).get("Idempotency-Key"),
    });
    if (url.pathname === "/v1/tasks") return json({ id: TASK, title: body.title }, 201);
    if (url.pathname === `/v1/tasks/${TASK}/flow`) return json({ id: "f", flow: body.flow }, 201);
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, posts };
}

function renderPanel() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <NewTaskPanel onClose={() => {}} />
      </WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([page]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("new task with a flow", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("starts the person's default flow on the task it creates", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderPanel();

    const flow = await screen.findByLabelText("Flow");
    await waitFor(() => expect((flow as HTMLSelectElement).value).toBe("design-plan-build"));
    await user.click(screen.getByRole("radio", { name: "Describe it" }));
    await user.type(screen.getByLabelText("Title"), "Add the cart");
    await user.click(screen.getByRole("button", { name: "Create ready task" }));

    await waitFor(() =>
      expect(api.posts.map(({ path }) => path)).toEqual(["/v1/tasks", `/v1/tasks/${TASK}/flow`]),
    );
    const [create, start] = api.posts;
    expect(start?.body).toEqual({ flow: "design-plan-build" });
    expect(create?.key).toMatch(/^web-io\.magentos\.task\.create-/);
    expect(start?.key).toMatch(/^web-io\.magentos\.flow\.start-/);
  });
});
