// @vitest-environment jsdom
/**
 * The skills centre, used as an operator does: write a draft, read what the
 * scan says, approve that text, and assign it. The page, the real workspace
 * provider and the real queries run against a fake API that keeps state, with
 * a slow list so stale data would show.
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
import { inventorySearch } from "@/domain/inventory";
import { InventoryPage } from "@/features/inventory/InventoryPage";
import { WorkspaceProvider } from "@/workspace/context";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "22222222-2222-4222-8222-222222222222";
const PROJECT = "11111111-1111-4111-8111-111111111111";

type Skill = {
  id: string;
  organization_id: string;
  name: string;
  description: string;
  body: string;
  version: number;
  content_hash: string;
  status: "draft" | "approved";
  source: null;
  approved_by: null;
  created_at: string;
  updated_at: string;
};

function fakeApi() {
  const skills: Skill[] = [];
  const assignments: { scope: string; scope_id: string }[] = [];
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
            capabilities: ["io.magentos.catalog.manage"],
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
              {
                id: PROJECT,
                mrn: `mrn:io.magentos:project:${PROJECT}`,
                name: "app",
                created_at: "2026-01-01T00:00:00Z",
                max_lease_seconds: 300,
                owner: { owner_type: "organization", owner_id: ORGANIZATION },
              },
            ],
            next_cursor: null,
          });
        case "/v1/connections":
          return json({ connections: [], next_cursor: null });
        case `/v1/organizations/${ORGANIZATION}/skills`: {
          const snapshot = [...skills];
          await new Promise((resolve) => setTimeout(resolve, 20));
          return json({ skills: snapshot });
        }
        default:
          if (url.pathname.endsWith("/scan")) {
            return json({
              findings: [{ severity: "warn", message: "links to somewhere", line: 5 }],
            });
          }
          if (url.pathname.endsWith("/assignments")) return json({ assignments: [...assignments] });
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    if (method === "POST" && url.pathname === `/v1/organizations/${ORGANIZATION}/skills`) {
      const skill: Skill = {
        id: crypto.randomUUID(),
        organization_id: ORGANIZATION,
        name: body.name,
        description: "d",
        body: body.body,
        version: 1,
        content_hash: "hash-1",
        status: "draft",
        source: null,
        approved_by: null,
        created_at: "2026-01-01T00:00:00Z",
        updated_at: "2026-01-01T00:00:00Z",
      };
      skills.push(skill);
      return json(skill, 201);
    }
    if (method === "POST" && url.pathname.endsWith("/approve")) {
      const skill = skills.find((candidate) => url.pathname.includes(candidate.id));
      if (skill) skill.status = "approved";
      return json(skill);
    }
    if (method === "POST" && url.pathname.endsWith("/assignments")) {
      assignments.push(body);
      return json(body);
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
    path: "/inventory",
    validateSearch: inventorySearch,
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <InventoryPage />
      </WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([page]),
    history: createMemoryHistory({ initialEntries: ["/inventory?kind=skills"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("skills centre", () => {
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

  it("writes a draft, reads the scan, approves that text, and assigns it", async () => {
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByText("No skills yet.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "New skill" }));
    // The template's front matter already names the skill; a typed name wins.
    expect((screen.getByLabelText("Skill name") as HTMLInputElement).placeholder).toBe("my-skill");
    await user.clear(screen.getByLabelText("Skill name"));
    await user.type(screen.getByLabelText("Skill name"), "review");
    await user.click(screen.getByRole("button", { name: "Create draft" }));
    // The new draft opens with what the scan found.
    expect(await screen.findByLabelText("Text of the skill")).toBeTruthy();
    expect(await screen.findByText(/links to somewhere/)).toBeTruthy();
    expect(screen.getByText(/Draft: no agent receives it/)).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Approve this text" }));
    await waitFor(() =>
      expect(api.calls.some((call) => call.path.endsWith("/approve"))).toBe(true),
    );
    expect(api.calls.find((call) => call.path.endsWith("/approve"))?.body).toEqual({
      content_hash: "hash-1",
    });
    expect(await screen.findByText(/Approved: agents receive this text/)).toBeTruthy();

    // Approved and assigned nowhere: the next step is to choose where it goes.
    await user.click(screen.getByRole("button", { name: "Choose where it goes" }));
    await user.click(screen.getByRole("switch", { name: "Assign to project app" }));
    await waitFor(() =>
      expect(api.calls.find((call) => call.path.endsWith("/assignments"))?.body).toEqual({
        scope: "project",
        scope_id: PROJECT,
      }),
    );
    // Assigned directly now: the tree says so.
    await waitFor(() =>
      expect(
        screen.getByRole("switch", { name: "Assign to project app" }).getAttribute("aria-checked"),
      ).toBe("true"),
    );
  });
});
