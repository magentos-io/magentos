// @vitest-environment jsdom
/**
 * The guardrails centre, used as an operator does: edit the tree, see the
 * text follow, judge a change against the draft, and save. The page, the real
 * workspace provider and the real queries run against a fake API that keeps
 * state, with a slow read so stale data would show.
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

const PROJECT = "11111111-1111-4111-8111-111111111111";

function fakeApi() {
  let version = 0;
  let document: unknown = { guardrails: [] };
  const puts: unknown[] = [];
  const simulations: unknown[] = [];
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
            capabilities: ["io.magentos.catalog.manage"],
          });
        case "/v1/organizations":
          return json({ organizations: [], next_cursor: null });
        case "/v1/projects":
          return json({
            projects: [
              {
                id: PROJECT,
                mrn: `mrn:io.magentos:project:${PROJECT}`,
                name: "app",
                created_at: "2026-01-01T00:00:00Z",
                max_lease_seconds: 300,
              },
            ],
            next_cursor: null,
          });
        case `/v1/guardrails/project/${PROJECT}`: {
          const snapshot = { scope: "project", scope_id: PROJECT, version, document };
          await new Promise((resolve) => setTimeout(resolve, 20));
          return json(snapshot);
        }
        default:
          return json(
            { guardrails: [], code: "NOT_FOUND", message: url.pathname, retryable: false },
            404,
          );
      }
    }
    if (url.pathname === "/v1/guardrails/validate") {
      try {
        return json({
          valid: true,
          error: null,
          document: JSON.parse(body.document),
          warnings: [],
        });
      } catch {
        return json({ valid: false, error: "document: not valid", document: null, warnings: [] });
      }
    }
    if (url.pathname === "/v1/guardrails/simulate") {
      simulations.push(body);
      return json({
        verdict: { type: "deny", guardrails: ["guardrail-1"] },
        rules: [
          {
            name: "guardrail-1",
            evaluated: true,
            applied: true,
            nodes: [{ path: "when", kind: "actor_kind", result: "matched" }],
          },
        ],
      });
    }
    if (method === "PUT" && url.pathname === `/v1/guardrails/project/${PROJECT}`) {
      puts.push(body);
      version += 1;
      document = body;
      return json({ scope: "project", scope_id: PROJECT, version, document });
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, puts, simulations };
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
    history: createMemoryHistory({ initialEntries: ["/inventory?kind=guardrails"] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("guardrails centre", () => {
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

  it("adds a guardrail, shows it as text, judges a change, and saves it", async () => {
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByText("No guardrails yet.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Blank rule" }));

    // The new rule opens beside the list.
    expect(await screen.findByLabelText("Name of guardrail-1")).toBeTruthy();

    // Judging a change paints what the root node found.
    await user.click(screen.getByRole("button", { name: "Judge the change" }));
    expect(await screen.findByText("Refused by guardrail-1.")).toBeTruthy();
    expect(document.querySelector('[data-path="when"]')?.getAttribute("data-result")).toBe(
      "matched",
    );
    expect(api.simulations).toHaveLength(1);

    // The rules and the text are one document.
    await user.click(screen.getByRole("button", { name: /Whole document/ }));
    expect((screen.getByLabelText("Document") as HTMLTextAreaElement).value).toContain(
      '"name": "guardrail-1"',
    );

    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.puts).toHaveLength(1));
    expect(JSON.stringify(api.puts[0])).toContain("guardrail-1");
    expect(await screen.findByText("Saved as version 1.")).toBeTruthy();
  }, 20_000);

  it("creates a preset through the wizard and lists it", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("No guardrails yet.");
    await user.click(screen.getByRole("button", { name: "New guardrail" }));

    await user.click(await screen.findByRole("button", { name: /Protect a branch/ }));
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect((screen.getByLabelText("Name of protect-main") as HTMLInputElement).value).toBe(
      "protect-main",
    );
    await user.click(screen.getByRole("button", { name: "Next" }));
    await user.click(screen.getByRole("button", { name: "Next" }));
    await user.click(screen.getByRole("button", { name: "Create guardrail" }));

    // It was saved, and it opens.
    await waitFor(() => expect(api.puts).toHaveLength(1));
    expect(JSON.stringify(api.puts[0])).toContain("protect-main");
    expect(await screen.findByRole("heading", { name: "protect-main" })).toBeTruthy();
  });

  it("imports a document through the wizard once the API calls it valid", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("No guardrails yet.");
    await user.click(screen.getByRole("button", { name: "New guardrail" }));
    await user.click(screen.getByRole("button", { name: /Import a document/ }));
    await user.click(screen.getByRole("button", { name: "Next" }));

    const next = screen.getByRole("button", { name: "Next" }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
    await user.click(screen.getByLabelText("Imported document"));
    await user.paste(
      '{"guardrails":[{"name":"imported","moments":["propose"],"when":{"type":"actor_kind","is":"agent"},"then":{"type":"warn"}}]}',
    );
    await screen.findByText(/Valid: 1 guardrail/);
    expect(next.disabled).toBe(false);
  });

  it("keeps Save off while the text is not a valid document", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("No guardrails yet.");
    await user.click(screen.getByRole("button", { name: "Blank rule" }));
    await user.click(await screen.findByRole("button", { name: /Whole document/ }));
    const text = screen.getByLabelText("Document");
    await user.clear(text);
    await user.type(text, "nope");
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
