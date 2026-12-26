// @vitest-environment jsdom
/**
 * A person saves their own defaults: the card reads what is saved, a change
 * is sent once under one key against the revision it saw, and the next read
 * says what was saved.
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
import { PreferencesCard } from "./PreferencesCard";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

function fakeApi() {
  let revision = 1;
  let document: Record<string, unknown> = { default_flow: "design-plan-build" };
  const puts: {
    body: { document: Record<string, unknown>; expected_revision: number };
    key: string | null;
  }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const response = () => ({
    key: { kind: "preferences", scope: { scope: "user", id: "u" }, name: "default" },
    revision,
    status: "approved",
    enforced: false,
    content_hash: "h",
    document,
    updated_by: null,
    updated_at: null,
  });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    if ((init?.method ?? "GET") === "GET") {
      if (url.pathname === "/v1/me") {
        return json({
          principal: { kind: "user", user_id: "u", admin: false },
          server_version: "test",
          capabilities: [],
        });
      }
      if (url.pathname === "/v1/me/preferences") return json(response());
      return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
    const body = JSON.parse(String(init?.body));
    puts.push({ body, key: new Headers(init?.headers).get("Idempotency-Key") });
    document = body.document;
    revision += 1;
    return json(response());
  };
  return { handler, puts };
}

function renderCard() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <PreferencesCard />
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

describe("my preferences", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("user-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("shows what is saved and saves a change against the revision it saw", async () => {
    const api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
    const user = userEvent.setup();
    renderCard();

    const flow = await screen.findByLabelText("Default flow");
    await waitFor(() => expect((flow as HTMLInputElement).value).toBe("design-plan-build"));
    await user.clear(flow);
    await user.type(flow, "quick-fix");
    await user.click(screen.getByRole("switch", { name: "A flow waits for me to approve a step" }));
    await user.click(screen.getByRole("button", { name: "Save preferences" }));

    await waitFor(() => expect(api.puts).toHaveLength(1));
    const [put] = api.puts;
    expect(put?.key).toMatch(/^web-io\.magentos\.document\.save-/);
    expect(put?.body.expected_revision).toBe(1);
    expect(put?.body.document).toMatchObject({
      default_flow: "quick-fix",
      notify: { on_approval: true, on_decision: false, on_split_proposal: false },
    });
  });
});
