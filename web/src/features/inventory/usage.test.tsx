// @vitest-environment jsdom
/**
 * What analytics adds to the inventory: how often each skill was delivered and
 * how those attempts ended, how often each guardrail and each node of its
 * tree held, and nothing at all, quietly, when the deployment runs no
 * analytics. The real pages and queries run against a fake API.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { inventorySearch } from "@/domain/inventory";
import { InventoryPage } from "@/features/inventory/InventoryPage";
import { WorkspaceProvider } from "@/workspace/context";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

const ORGANIZATION = "22222222-2222-4222-8222-222222222222";
const PROJECT = "11111111-1111-4111-8111-111111111111";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

const skill = (name: string, status: "draft" | "approved") => ({
  id: crypto.randomUUID(),
  organization_id: ORGANIZATION,
  name,
  description: "d",
  body: "text",
  version: 2,
  content_hash: "hash",
  status,
  source: null,
  approved_by: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
});

const GUARDRAIL = {
  name: "no-force-push",
  description: "",
  moments: ["propose"],
  when: {
    type: "all",
    of: [
      { type: "actor_kind", kind: "agent" },
      { type: "actor_kind", kind: "user" },
    ],
  },
  // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
  then: { type: "deny" },
};

/** The analytics answer to one query, a table of groups. */
function table(dimensions: string[], metrics: string[], rows: (string | number)[][]) {
  return json({
    columns: [
      ...dimensions.map((name) => ({ kind: "dimension", name })),
      ...metrics.map((name) => ({ kind: "metric", name })),
    ],
    rows,
    truncated: false,
    freshness: { as_of: "2026-01-01T00:00:00Z", lag_seconds: 0 },
  });
}

function analytics(body: { metrics: string[]; group_by: string[] }) {
  const { metrics, group_by: groupBy } = body;
  if (metrics.includes("skill.deliveries")) {
    return groupBy.includes("version")
      ? table(groupBy, metrics, [
          ["review", "2", 10, 8, 600],
          ["review", "1", 2, 0, 1200],
        ])
      : table(groupBy, metrics, [["review", 12, 8, 600]]);
  }
  if (metrics.includes("guardrail.node_matches")) {
    return table(["guardrail", "node"], metrics, [
      ["no-force-push", "when", 40, 40],
      ["no-force-push", "when.of[0]", 40, 40],
      ["no-force-push", "when.of[1]", 0, 40],
    ]);
  }
  return table(["verdict"], metrics, [
    ["allow", 30],
    ["deny", 10],
  ]);
}

function fakeApi(options: { analytics: boolean }) {
  return async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    if (url.pathname === "/analytics/v1/query") {
      if (!options.analytics) {
        return json({ code: "ANALYTICS_DISABLED", message: "none", retryable: false }, 404);
      }
      return analytics(JSON.parse(String(init?.body)));
    }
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
        case `/v1/organizations/${ORGANIZATION}/skills`:
          return json({ skills: [skill("review", "approved"), skill("draft-only", "draft")] });
        case `/v1/guardrails/project/${PROJECT}`:
          return json({
            scope: "project",
            scope_id: PROJECT,
            version: 1,
            document: { guardrails: [GUARDRAIL] },
          });
        default:
          if (url.pathname.endsWith("/scan")) return json({ findings: [] });
          if (url.pathname.endsWith("/assignments")) return json({ assignments: [] });
      }
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
}

function renderPage(search: string) {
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
    history: createMemoryHistory({ initialEntries: [`/inventory?${search}`] }),
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("inventory analytics", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    vi.stubGlobal("scrollTo", () => {});
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  describe("with analytics", () => {
    beforeEach(() => {
      vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: true })));
    });

    it("says on each approved skill how often it was delivered and how it went", async () => {
      renderPage("kind=skills");
      expect(
        await screen.findByText("Delivered 12× in 30 days · 67% of attempts integrated"),
      ).toBeTruthy();
      // A draft is never delivered: nothing is said of it.
      expect(screen.queryByText(/Not delivered/)).toBeNull();
    });

    it("breaks one skill down by version, and says it is a correlation", async () => {
      renderPage("kind=skills");
      await userEvent.click(await screen.findByRole("button", { name: /^review/ }));
      await userEvent.click(await screen.findByRole("tab", { name: "Usage" }));
      const usage = await screen.findByRole("region", { name: "Usage" });
      const rows = within(usage).getAllByRole("row");
      // Header, then the newest version first.
      expect(within(rows[1] as HTMLElement).getByText("v2")).toBeTruthy();
      expect(within(rows[1] as HTMLElement).getByText("80%")).toBeTruthy();
      expect(within(rows[1] as HTMLElement).getByText("10 min")).toBeTruthy();
      expect(within(rows[2] as HTMLElement).getByText("v1")).toBeTruthy();
      expect(within(usage).getByText(/a correlation, not a cause/)).toBeTruthy();
    });

    it("lists how often a guardrail was judged and held, and how judgements ended", async () => {
      renderPage("kind=guardrails");
      expect(await screen.findByText("40 / 40")).toBeTruthy();
      expect((await screen.findByTestId("verdicts")).textContent).toContain("30 allow · 10 deny");
    });

    it("marks the nodes that never held or always did", async () => {
      renderPage("kind=guardrails&id=no-force-push");
      // The root and its first child both held every time.
      expect(await screen.findAllByText(/held 40\/40 · always held/)).toHaveLength(2);
      expect(await screen.findByText(/held 0\/40 · never held/)).toBeTruthy();
    });
  });

  describe("without analytics", () => {
    beforeEach(() => {
      vi.stubGlobal("fetch", vi.fn(fakeApi({ analytics: false })));
    });

    it("lists skills and guardrails without a figure, and without an error", async () => {
      renderPage("kind=skills");
      expect(await screen.findByText("review")).toBeTruthy();
      expect(screen.queryByText(/Delivered|Not delivered/)).toBeNull();
      expect(screen.queryByRole("alert")).toBeNull();
      cleanup();

      renderPage("kind=guardrails");
      expect(await screen.findByText("no-force-push")).toBeTruthy();
      expect(screen.queryByText("Judged / held")).toBeNull();
      expect(screen.queryByTestId("verdicts")).toBeNull();
    });

    it("shows the tree without badges", async () => {
      renderPage("kind=guardrails&id=no-force-push");
      expect(await screen.findByLabelText("Kind of when")).toBeTruthy();
      expect(screen.queryByText(/held \d+\/\d+|not looked at/)).toBeNull();
    });
  });
});
