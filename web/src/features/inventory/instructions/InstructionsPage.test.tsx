// @vitest-environment jsdom
/**
 * The instructions of the inventory, used as an operator does: write a
 * draft, approve that text, assign it to the organization and lock it, then
 * see a lower block of the same name refused; and the view of a node, with
 * its badges and its gauge. The page, the real workspace provider and the real
 * queries run against a fake API that keeps state, with a slow list so stale
 * data would show.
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
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { ScopeInstructions } from "@/components/ScopeInstructions";
import { inventorySearch } from "@/domain/inventory";
import { InventoryPage } from "@/features/inventory/InventoryPage";
import { WorkspaceProvider } from "@/workspace/context";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "22222222-2222-4222-8222-222222222222";
const PROJECT = "11111111-1111-4111-8111-111111111111";
const REPOSITORY = "33333333-3333-4333-8333-333333333333";

type Instruction = {
  id: string;
  organization_id: string;
  name: string;
  description: string;
  body: string;
  version: number;
  content_hash: string;
  status: "draft" | "approved";
  approved_by: null;
  created_at: string;
  updated_at: string;
};
type Assignment = { instruction: string; scope: string; scope_id: string; locked: boolean };

function fakeApi() {
  const instructions: Instruction[] = [];
  const assignments: Assignment[] = [];
  const calls: { method: string; path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (method !== "GET") calls.push({ method, path: url.pathname, body });
    const id = url.pathname.split("/")[3] ?? "";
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
        case `/v1/organizations/${ORGANIZATION}/instructions`: {
          const snapshot = instructions.map((instruction) => ({ ...instruction }));
          await new Promise((resolve) => setTimeout(resolve, 20));
          return json({ instructions: snapshot });
        }
        case "/v1/instructions/effective":
          return json({
            entries: [
              {
                instruction_id: "a",
                name: "security",
                version: 2,
                content_hash: "h",
                scope: "organization",
                scope_id: ORGANIZATION,
                origin: "inherited",
                replaces: null,
                locked: true,
              },
              {
                instruction_id: "b",
                name: "style",
                version: 1,
                content_hash: "h",
                scope: "repository",
                scope_id: REPOSITORY,
                origin: "defined_here",
                replaces: {
                  instruction_id: "c",
                  version: 3,
                  scope: "project",
                  scope_id: PROJECT,
                },
                locked: false,
              },
            ],
            rendered_bytes: 8192,
            limit_bytes: 32768,
          });
        default:
          if (url.pathname.endsWith("/scan")) return json({ findings: [] });
          if (url.pathname.endsWith("/assignments")) {
            return json({
              assignments: assignments
                .filter((assignment) => assignment.instruction === id)
                .map(({ scope, scope_id, locked }) => ({ scope, scope_id, locked })),
            });
          }
          return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
      }
    }
    if (method === "POST" && url.pathname === `/v1/organizations/${ORGANIZATION}/instructions`) {
      const instruction: Instruction = {
        id: crypto.randomUUID(),
        organization_id: ORGANIZATION,
        name: body.name,
        description: body.description,
        body: body.body,
        version: 1,
        content_hash: `hash-${instructions.length + 1}`,
        status: "draft",
        approved_by: null,
        created_at: "2026-01-01T00:00:00Z",
        updated_at: "2026-01-01T00:00:00Z",
      };
      instructions.push(instruction);
      return json(instruction, 201);
    }
    if (method === "POST" && url.pathname.endsWith("/approve")) {
      const instruction = instructions.find((candidate) => candidate.id === id);
      if (instruction) instruction.status = "approved";
      return json(instruction);
    }
    if (method === "POST" && url.pathname.endsWith("/assignments")) {
      const name = instructions.find((candidate) => candidate.id === id)?.name;
      const locked = assignments.some(
        (held) =>
          held.scope === "organization" &&
          held.locked &&
          instructions.find((candidate) => candidate.id === held.instruction)?.name === name,
      );
      if (body.scope !== "organization" && locked) {
        return json(
          {
            code: "INSTRUCTION_LOCKED",
            message: `the instruction \`${name}\` is locked at the organisation`,
            retryable: false,
          },
          409,
        );
      }
      const existing = assignments.find(
        (held) =>
          held.instruction === id && held.scope === body.scope && held.scope_id === body.scope_id,
      );
      if (existing) existing.locked = body.locked;
      else assignments.push({ instruction: id, ...body });
      return json(body);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, calls };
}

function renderAt(entry: string, page: () => ReactNode) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const root = createRootRoute();
  const route = createRoute({
    getParentRoute: () => root,
    path: "/inventory",
    validateSearch: inventorySearch,
    component: () => (
      <WorkspaceProvider fallback={() => <p>loading</p>}>{page()}</WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([route]),
    history: createMemoryHistory({ initialEntries: [entry] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("instructions", () => {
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

  async function write(user: ReturnType<typeof userEvent.setup>, name: string, text: string) {
    await user.type(screen.getByLabelText("Instruction name"), name);
    const editor = screen.getByLabelText("Text of the instruction");
    await user.click(editor);
    await user.keyboard(text);
    await user.click(screen.getByRole("button", { name: "Create draft" }));
    expect(await screen.findByText(/Draft: no agent receives it/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Approve this text" }));
    expect(await screen.findByText(/Approved: agents receive this block/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Choose where it goes" }));
  }

  it("writes a block, locks it at the organization, and shows a lower one refused", async () => {
    const user = userEvent.setup();
    renderAt("/inventory?kind=instructions", () => <InventoryPage />);

    expect(await screen.findByText("No instructions yet.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "New instruction" }));
    await write(user, "security", "Never push secrets.");
    expect(api.calls.find((call) => call.path.endsWith("/approve"))?.body).toEqual({
      content_hash: "hash-1",
    });

    await user.click(screen.getByRole("checkbox", { name: "Assign to organization Acme" }));
    const lock = await screen.findByRole("checkbox", {
      name: "Lock security at the organization",
    });
    await user.click(lock);
    await waitFor(() =>
      expect(api.calls.filter((call) => call.path.endsWith("/assignments")).at(-1)?.body).toEqual({
        scope: "organization",
        scope_id: ORGANIZATION,
        locked: true,
      }),
    );
    expect(await screen.findByText(/Locked: no project, repository, or agent/)).toBeTruthy();

    // A second block of the same name cannot go to a project.
    await user.click(screen.getByRole("button", { name: "New instruction" }));
    await write(user, "security", "Push what you like.");
    await user.click(screen.getByRole("checkbox", { name: "Assign to project app" }));
    const refusal = await screen.findByRole("alert");
    expect(refusal.textContent).toMatch(/`security` is locked at the organi[sz]ation/);
  }, 20_000);

  it("shows where each block of a node comes from, and how full the preamble is", async () => {
    renderAt("/inventory", () => (
      <ScopeInstructions
        scope="repository"
        id={REPOSITORY}
        nameOf={(scope, id) => (scope === "project" && id === PROJECT ? "app" : null)}
      />
    ));
    const view = within(await screen.findByLabelText("Instructions"));
    expect(await view.findByText("Inherited from organization")).toBeTruthy();
    expect(view.getByText("Locked")).toBeTruthy();
    expect(view.getByText("Defined here")).toBeTruthy();
    expect(view.getByText("Replaces the one of project app")).toBeTruthy();
    expect(view.getByText(/2 block\(s\) · 8 KiB of 32 KiB/)).toBeTruthy();
    expect(
      view.getByRole("progressbar", { name: "Size of the preamble" }).getAttribute("aria-valuenow"),
    ).toBe("8192");
  });
});
