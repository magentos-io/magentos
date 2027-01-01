// @vitest-environment jsdom
/**
 * A person ends the session of a connected app: the card lists what the
 * identity service says, asks before it ends one, sends the end once under
 * one key, and the next read no longer lists it. The list is slow, so a
 * stale one would still show the app.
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
import { ConnectedAppsCard } from "./ConnectedAppsCard";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const NOW = Date.now();
const ago = (seconds: number) => new Date(NOW - seconds * 1000).toISOString();

function session(id: string, name: string, agent: string | null) {
  return {
    id,
    client_id: `mcl_${id}`,
    client_name: name,
    agent_id: "11111111-2222-3333-4444-555555555555",
    agent_name: agent,
    created_at: ago(7200),
    last_used_at: ago(120),
    expires_at: new Date(NOW + 86_400_000).toISOString(),
  };
}

function fakeApi() {
  let sessions = [
    session("s1", "Claude Code", "Ada's agent"),
    session("s2", "<img src=x onerror=alert(1)>", null),
  ];
  const ended: { path: string; key: string | null }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    if (method === "GET") {
      if (url.pathname === "/v1/me") {
        return json({
          principal: { kind: "user", user_id: "u", admin: false },
          server_version: "test",
          capabilities: [],
        });
      }
      if (url.pathname === "/identity/v1/oauth/sessions") {
        const snapshot = sessions;
        await new Promise((resolve) => setTimeout(resolve, 30));
        return json({ sessions: snapshot });
      }
      return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
    if (method === "DELETE" && url.pathname.startsWith("/identity/v1/oauth/sessions/")) {
      ended.push({ path: url.pathname, key: new Headers(init?.headers).get("Idempotency-Key") });
      const id = url.pathname.split("/").pop();
      const gone = sessions.find((candidate) => candidate.id === id);
      sessions = sessions.filter((candidate) => candidate.id !== id);
      return json({ ...gone, revoked_at: new Date().toISOString() });
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, ended };
}

function renderCard() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <ConnectedAppsCard />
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

describe("connected apps", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("user-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("lists each app with its agent and shows what an app calls itself as text", async () => {
    vi.stubGlobal("fetch", vi.fn(fakeApi().handler));
    renderCard();

    expect(await screen.findByText("Claude Code")).toBeTruthy();
    expect(screen.getByText("Ada's agent")).toBeTruthy();
    // A name with markup is text, and an agent without a name shows its short id.
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText("AGT-1111")).toBeTruthy();
  });

  it("asks before ending an app, ends it once under one key, and stops listing it", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderCard();

    await user.click(await screen.findByRole("button", { name: "End Claude Code" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Disconnect Claude Code?")).toBeTruthy();
    expect(api.ended).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Disconnect" }));

    await waitFor(() => expect(api.ended).toHaveLength(1));
    expect(api.ended[0]?.path).toBe("/identity/v1/oauth/sessions/s1");
    expect(api.ended[0]?.key).toMatch(/^web-io\.magentos\.connected-session\.end-/);
    await waitFor(() => expect(screen.queryByText("Claude Code")).toBeNull());
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
  });

  it("says when no app is connected", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = new URL(String(input), "http://localhost");
        const body =
          url.pathname === "/v1/me"
            ? {
                principal: { kind: "user", user_id: "u", admin: false },
                server_version: "test",
                capabilities: [],
              }
            : { sessions: [] };
        return new Response(JSON.stringify(body), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }),
    );
    renderCard();

    expect(await screen.findByText("No app is connected.")).toBeTruthy();
  });
});
