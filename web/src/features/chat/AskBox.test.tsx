// @vitest-environment jsdom
/**
 * Asking an idle agent for something, as a person does from its conversation:
 * the real box and queries against a fake API that keeps what was created,
 * with a slow repository list so the box is seen before it has one.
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
import { AskBox } from "./AskBox";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const SHA = "b".repeat(40);

/** An API with one repository on GitHub that opens issues and creates tasks. */
function fakeApi({ failFirstTask = false } = {}) {
  const posts: { path: string; key: string | null; body: Record<string, unknown> }[] = [];
  const issues = new Map<string, unknown>();
  let taskFailures = failFirstTask ? 1 : 0;
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const key = new Headers(init?.headers).get("Idempotency-Key");
    if (method === "GET") {
      if (url.pathname === "/v1/repositories") {
        await new Promise((resolve) => setTimeout(resolve, 30));
        return json({
          repositories: [
            { id: "repo-1", name: "app", project_id: "p", git_remote_url: "https://x/acme/app" },
          ],
        });
      }
      if (url.pathname === "/v1/repositories/repo-1/head") {
        return json({
          repository_id: "repo-1",
          ref: "refs/heads/main",
          sha: SHA,
          connection_id: "conn-1",
          target: "acme/app",
        });
      }
      return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
    const body = JSON.parse(String(init?.body ?? "{}"));
    posts.push({ path: url.pathname, key, body });
    if (url.pathname === "/v1/connections/conn-1/issues") {
      // One issue per key, as the API keeps it.
      const issue = issues.get(key ?? "") ?? {
        external_id: `acme/app#${issues.size + 1}`,
        title: body.title,
        description: body.description,
        state: "open",
        url: `https://github.com/acme/app/issues/${issues.size + 1}`,
        labels: [],
        assignees: [],
        updated_at: null,
        version: null,
      };
      issues.set(key ?? "", issue);
      return json(issue, 201);
    }
    if (url.pathname === "/v1/tasks") {
      if (taskFailures > 0) {
        taskFailures -= 1;
        return json({ code: "INTERNAL_ERROR", message: "try later", retryable: true }, 500);
      }
      return json({ id: "task-1", title: body.title, status: "ready", ...body }, 201);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, posts, issues };
}

function renderBox() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/chat",
    component: () => <AskBox agentId="agent-1" agentName="Ada" projectId="p" asked={[]} />,
  });
  const task = createRoute({
    getParentRoute: () => root,
    path: "/tasks/$taskId",
    component: () => null,
  });
  const router = createRouter({
    routeTree: root.addChildren([page, task]),
    history: createMemoryHistory({ initialEntries: ["/chat"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("asking an idle agent", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("opens the issue, then creates the task assigned to the agent and linked to it", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderBox();

    await user.click(await screen.findByLabelText("Create the task directly"));
    const button = await screen.findByRole("button", { name: "Ask Ada" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    await user.type(
      screen.getByLabelText("Request to Ada"),
      "Speed up the login{Enter}It takes 4 seconds.",
    );
    expect(await screen.findByText(/Also open an issue in acme\/app/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Ask Ada" }));

    await waitFor(() => expect(api.posts.map((post) => post.path)).toContain("/v1/tasks"));
    expect(api.posts.map((post) => post.path)).toEqual([
      "/v1/connections/conn-1/issues",
      "/v1/tasks",
    ]);
    expect(api.posts[0]?.body).toMatchObject({ target: "acme/app", title: "Speed up the login" });
    expect(api.posts[1]?.body).toEqual({
      repository_id: "repo-1",
      title: "Speed up the login",
      description: "Speed up the login\nIt takes 4 seconds.",
      base_sha: SHA,
      assigned_agent_id: "agent-1",
      external_link: {
        connection_id: "conn-1",
        external_id: "acme/app#1",
        url: "https://github.com/acme/app/issues/1",
      },
    });
    await waitFor(() =>
      expect((screen.getByLabelText("Request to Ada") as HTMLTextAreaElement).value).toBe(""),
    );
  });

  it("sends again under the same keys after a failure, so no second issue is opened", async () => {
    const api = fakeApi({ failFirstTask: true });
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderBox();

    await user.click(await screen.findByLabelText("Create the task directly"));
    await screen.findByText(/Also open an issue in acme\/app/);
    await user.type(screen.getByLabelText("Request to Ada"), "Fix the build");
    await user.click(screen.getByRole("button", { name: "Ask Ada" }));
    await user.click(await screen.findByRole("button", { name: "Try again" }));

    await waitFor(() =>
      expect(api.posts.filter((post) => post.path === "/v1/tasks")).toHaveLength(2),
    );
    const keys = (path: string) =>
      new Set(api.posts.filter((post) => post.path === path).map((post) => post.key));
    expect(keys("/v1/connections/conn-1/issues").size).toBe(1);
    expect(keys("/v1/tasks").size).toBe(1);
    expect(api.issues.size).toBe(1);
  });

  it("creates no issue when asked not to", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderBox();

    await user.click(await screen.findByLabelText("Create the task directly"));
    await user.click(await screen.findByLabelText(/Also open an issue in acme\/app/));
    await user.type(screen.getByLabelText("Request to Ada"), "Bump the deps");
    await user.click(screen.getByRole("button", { name: "Ask Ada" }));

    await waitFor(() => expect(api.posts).toHaveLength(1));
    expect(api.posts[0]?.path).toBe("/v1/tasks");
    expect(api.posts[0]?.body).not.toHaveProperty("external_link");
  });

  it("opens a discussion by default: a hello is no task and opens no issue", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderBox();

    expect(await screen.findByText(/answers here without changing anything/)).toBeTruthy();
    expect(screen.queryByText(/Also open an issue/)).toBeNull();
    await waitFor(() => expect(api.posts).toHaveLength(0));
    await user.type(screen.getByLabelText("Request to Ada"), "hello");
    const send = screen.getByRole("button", { name: "Send" });
    await waitFor(() => expect((send as HTMLButtonElement).disabled).toBe(false));
    await user.click(send);

    await waitFor(() => expect(api.posts).toHaveLength(1));
    expect(api.posts[0]?.path).toBe("/v1/tasks");
    expect(api.posts[0]?.body).toEqual({
      repository_id: "repo-1",
      title: "hello",
      description: "hello",
      base_sha: SHA,
      assigned_agent_id: "agent-1",
      kind: "discussion",
    });
    expect(await screen.findByText(/Ada joins the conversation/)).toBeTruthy();
  });
});
