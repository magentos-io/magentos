// @vitest-environment jsdom
/**
 * The decisions a task waits on, walked as a person does: the cards, the real
 * workspace provider and the real queries run against a fake API that keeps
 * state, so what one answer changes is what the next read says.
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
import { FlowCard, SplitProposalCard } from "./DecisionCards";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const TASK = "11111111-1111-4111-8111-111111111111";
const PROPOSAL = "22222222-2222-4222-8222-222222222222";

/** An API with one flow run waiting at a gate and one proposed split. */
function fakeApi(capabilities: string[]) {
  let flowStatus = "waiting_approval";
  let proposalStatus = "pending";
  const posts: { path: string; body: unknown; key: string | null }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const run = () => ({
    id: "33333333-3333-4333-8333-333333333333",
    root_task_id: TASK,
    flow: "design-plan-build",
    flow_scope: null,
    flow_revision: 1,
    step: 1,
    step_id: flowStatus === "waiting_approval" ? "plan" : "build",
    attempt: 1,
    status: flowStatus,
    current_task_id: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
  });
  const proposal = () => ({
    id: PROPOSAL,
    task_id: TASK,
    planning_task_id: null,
    agent_id: "44444444-4444-4444-8444-444444444444",
    subtasks: [{ title: "Add the table" }, { title: "Add the route", depends_on: [0] }],
    reason: "too wide",
    status: proposalStatus,
    created_at: "2026-01-01T00:00:00Z",
    decided_at: null,
  });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    if (method === "GET") {
      switch (url.pathname) {
        case "/v1/me":
          return json({ principal: { kind: "operator" }, server_version: "test", capabilities });
        case `/v1/tasks/${TASK}/flow`:
          return json(run());
        case `/v1/tasks/${TASK}/split-proposals`:
          return json({ proposals: [proposal()] });
        default:
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    const headers = new Headers(init?.headers);
    posts.push({
      path: url.pathname,
      body: init?.body ? JSON.parse(String(init.body)) : undefined,
      key: headers.get("Idempotency-Key"),
    });
    if (url.pathname === `/v1/tasks/${TASK}/flow/approve`) {
      flowStatus = "running";
      return json(run());
    }
    if (url.pathname === `/v1/tasks/${TASK}/split-proposals/${PROPOSAL}/answer`) {
      proposalStatus = "accepted";
      return json(proposal());
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, posts };
}

function renderCards() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <FlowCard taskId={TASK} />
        <SplitProposalCard taskId={TASK} />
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

describe("decision cards", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("approves the step a flow waits for, once, under one key", async () => {
    const api = fakeApi(["io.magentos.task.create"]);
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderCards();

    await user.click(await screen.findByRole("button", { name: "Approve step" }));

    await waitFor(() => expect(screen.queryByRole("button", { name: "Approve step" })).toBeNull());
    const approvals = api.posts.filter(({ path }) => path.endsWith("/flow/approve"));
    expect(approvals).toHaveLength(1);
    expect(approvals[0]?.key).toMatch(/^web-io\.magentos\.flow\.approve-/);
  });

  it("creates the subtasks only when a person accepts the proposed split", async () => {
    const api = fakeApi(["io.magentos.task.create"]);
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderCards();

    expect(await screen.findByText("Add the route")).toBeTruthy();
    expect(api.posts).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Create the subtasks" }));

    await waitFor(() => expect(screen.queryByText("Add the route")).toBeNull());
    expect(api.posts).toEqual([
      expect.objectContaining({
        path: `/v1/tasks/${TASK}/split-proposals/${PROPOSAL}/answer`,
        body: { accept: true },
      }),
    ]);
  });

  it("offers no button to someone who may not create tasks", async () => {
    const api = fakeApi(["io.magentos.task.read"]);
    vi.stubGlobal("fetch", vi.fn(api.handler));
    renderCards();

    expect(await screen.findByText(/asks for a person's approval/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Approve step" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Create the subtasks" })).toBeNull();
  });
});
