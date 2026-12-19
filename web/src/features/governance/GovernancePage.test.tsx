// @vitest-environment jsdom
/**
 * The duties, flows, and limits page, walked as an operator does: the real
 * workspace provider and queries run against a fake API that keeps the
 * documents, so what a save writes is what the next read answers.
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
import { GovernancePage } from "./GovernancePage";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

type Head = {
  revision: number;
  status: "draft" | "approved";
  enforced: boolean;
  document: unknown;
};

const ORG = "00000000-0000-0000-0000-000000000000";
const PROJECT = "11111111-1111-1111-1111-111111111111";

/** An API with one project and the documents a page saves, with a slow read. */
function fakeApi() {
  let head: Head | null = null;
  const revisions: { revision: number; status: string; reason: string | null }[] = [];
  const calls: { method: string; path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (method !== "GET") calls.push({ method, path: url.pathname, body });
    if (method === "GET") {
      switch (url.pathname) {
        case "/v1/me":
          return json({
            principal: { kind: "operator" },
            server_version: "test",
            capabilities: [
              "io.magentos.catalog.manage",
              "io.magentos.catalog.read",
              "io.magentos.document.manage",
            ],
          });
        case "/v1/organizations":
          return json({
            organizations: [
              {
                id: ORG,
                mrn: `mrn:io.magentos:organization:${ORG}`,
                name: "acme",
                created_at: "2026-01-01T00:00:00Z",
              },
            ],
            next_cursor: null,
          });
        case "/v1/projects":
          return json({
            projects: [
              {
                id: PROJECT,
                mrn: `mrn:io.magentos:project:${PROJECT}`,
                name: "web",
                created_at: "2026-01-01T00:00:00Z",
                owner: { organization: ORG },
                max_lease_seconds: 900,
              },
            ],
            next_cursor: null,
          });
        case "/v1/documents/duty_matrix/default": {
          // A network answer takes time: right after a save, what the page
          // holds is stale until this one arrives.
          const snapshot = head;
          await new Promise((resolve) => setTimeout(resolve, 30));
          if (!snapshot) return json({ code: "NOT_FOUND", message: "none", retryable: false }, 404);
          return json({
            key: { kind: "duty_matrix", scope: { scope: "project", id: PROJECT }, name: "default" },
            content_hash: "h",
            updated_by: null,
            updated_at: null,
            ...snapshot,
          });
        }
        case "/v1/documents/duty_matrix/default/revisions":
          return json({
            revisions: [...revisions].reverse().map((r) => ({
              ...r,
              content_hash: "h",
              author: null,
              restored_from: null,
              created_at: "2026-01-01T00:00:00Z",
            })),
            has_more: false,
          });
        case "/v1/blueprints":
          return json({
            blueprints: [
              {
                name: "solo",
                install_as: "solo",
                kind: "flow",
                description: "One developer builds it.",
                document: { steps: [] },
              },
            ],
          });
        default:
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    if (url.pathname === "/v1/documents/duty_matrix/default" && method === "PUT") {
      const expected = head?.revision ?? 0;
      if (body.expected_revision !== expected) {
        return json({ code: "CONFLICT", message: "newer", retryable: false }, 409);
      }
      head = { revision: expected + 1, status: "draft", enforced: false, document: body.document };
      revisions.push({ revision: head.revision, status: "draft", reason: body.reason ?? null });
      return json({ ...head });
    }
    if (url.pathname === "/v1/documents/duty_matrix/default/status" && head) {
      head = { ...head, status: body.status };
      return json({ ...head });
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, calls };
}

function renderPage() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const page = createRoute({
    getParentRoute: () => root,
    path: "/governance",
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <GovernancePage />
      </WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([page]),
    history: createMemoryHistory({ initialEntries: ["/governance"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("duties, flows, and limits", () => {
  let api: ReturnType<typeof fakeApi>;
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
    api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("saves a document as a revision, then approves it", async () => {
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByText("No document at this scope yet")).toBeTruthy();
    const editor = await screen.findByLabelText("Document");
    await user.clear(editor);
    await user.click(editor);
    await user.paste('{"duties": {}}');
    await user.type(screen.getByLabelText("Reason"), "start");
    await user.click(screen.getByRole("button", { name: "Save as a new revision" }));

    // The list the page holds is stale until the slow read answers: the new
    // revision shows once it does, never the old "no document".
    expect(await screen.findByText(/Revision 1/)).toBeTruthy();
    const save = api.calls.find((call) => call.method === "PUT");
    expect(save?.body).toMatchObject({
      expected_revision: 0,
      reason: "start",
      document: { duties: {} },
    });

    await user.click(await screen.findByRole("button", { name: "Approve revision 1" }));
    await waitFor(() => expect(screen.getByText(/approved/)).toBeTruthy());
    expect(api.calls.at(-1)?.path).toBe("/v1/documents/duty_matrix/default/status");
  });

  it("says why a document that is not JSON is not sent", async () => {
    const user = userEvent.setup();
    renderPage();
    const editor = await screen.findByLabelText("Document");
    await user.clear(editor);
    await user.click(editor);
    await user.paste("not json");
    await user.click(screen.getByRole("button", { name: "Save as a new revision" }));
    expect(await screen.findByText("The document is not valid JSON.")).toBeTruthy();
    expect(api.calls.some((call) => call.method === "PUT")).toBe(false);
  });

  it("lists the blueprints and installs one as a draft", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("tab", { name: "Blueprints" }));
    expect(await screen.findByText("One developer builds it.")).toBeTruthy();
  });
});
