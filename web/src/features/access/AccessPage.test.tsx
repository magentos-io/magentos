// @vitest-environment jsdom
/**
 * The authorization center, walked as an administrator does: it lists the
 * roles and who holds them, says for one person which grant allows what,
 * defines a custom role, gives it, and takes it back. The page, the real
 * workspace provider and the real queries run against a fake API that keeps
 * state, with a slow binding list so a stale one would show.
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
import { accessSearch } from "@/domain/access";
import { WorkspaceProvider } from "@/workspace/context";
import { AccessPage } from "./AccessPage";

vi.mock("@/api/live", () => ({
  startLive: () => {},
  stopLive: () => {},
  useLive: () => ({ status: "connecting", commits: [] }),
}));

const ORGANIZATION = {
  id: "11111111-1111-4111-8111-111111111111",
  mrn: "mrn:io.magentos:organization:11111111-1111-4111-8111-111111111111",
  name: "Acme",
  created_at: "2026-01-01T00:00:00Z",
};
const ADA = {
  id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  mrn: "mrn:io.magentos:user:ada",
  name: "Ada",
  email: "ada@example.com",
  created_at: "2026-01-01T00:00:00Z",
  disabled_at: null,
};
const PROJECT = {
  id: "22222222-2222-4222-8222-222222222222",
  mrn: "mrn:io.magentos:project:22222222-2222-4222-8222-222222222222",
  name: "Shop",
  owner: { owner_type: "organization", owner_id: ORGANIZATION.id },
  max_lease_seconds: 900,
  created_at: "2026-01-01T00:00:00Z",
};
const REVIEW = "io.magentos.change.review";
const VIEW = "io.magentos.task.read";

type Row = { id?: string; [k: string]: unknown };

function fakeApi() {
  const roles: Row[] = [
    {
      role: "viewer",
      name: "viewer",
      description: "Reads.",
      permissions: [VIEW],
      predefined: true,
      created_at: null,
    },
    {
      role: "member",
      name: "member",
      description: "Works.",
      permissions: [VIEW, "io.magentos.task.create"],
      predefined: true,
      created_at: null,
    },
  ];
  const bindings: Row[] = [];
  const writes: { method: string; path: string; body: unknown }[] = [];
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
            capabilities: ["io.magentos.catalog.manage", "io.magentos.role.manage"],
          });
        case "/v1/organizations":
          return json({ organizations: [ORGANIZATION], next_cursor: null });
        case "/v1/projects":
          return json({ projects: [PROJECT], next_cursor: null });
        case "/v1/users":
          return json({ users: [ADA], next_cursor: null });
        case "/v1/groups":
          return json({ groups: [], next_cursor: null });
        case "/v1/roles":
          return json({ roles });
        case "/v1/role-bindings": {
          const snapshot = [...bindings];
          await new Promise((resolve) => setTimeout(resolve, 30));
          return json({ bindings: snapshot });
        }
        case "/identity/v1/users":
          return json({ accounts: [], next_cursor: null });
        default:
          if (/^\/v1\/projects\/[^/]+\/agents$/.test(url.pathname)) {
            return json({ agents: [], next_cursor: null });
          }
          return json({ tasks: [], changes: [], next_after: null, next_cursor: null });
      }
    }
    writes.push({ method, path: url.pathname, body });
    if (method === "POST" && url.pathname === "/v1/roles") {
      const role = {
        role: crypto.randomUUID(),
        description: "",
        ...body,
        predefined: false,
        created_at: "2026-01-02T00:00:00Z",
      };
      roles.push(role);
      return json(role, 201);
    }
    if (method === "POST" && url.pathname === "/v1/role-bindings") {
      const role = roles.find((candidate) => candidate.role === body.role);
      const binding = {
        id: crypto.randomUUID(),
        role_name: role?.name,
        created_by: null,
        created_at: "2026-01-02T00:00:00Z",
        ...body,
      };
      bindings.push(binding);
      return json(binding, 201);
    }
    if (method === "DELETE" && url.pathname.startsWith("/v1/role-bindings/")) {
      const at = bindings.findIndex((binding) => url.pathname.endsWith(String(binding.id)));
      const [gone] = bindings.splice(at, 1);
      return json(gone);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, writes };
}

async function open(tab: string) {
  const api = fakeApi();
  vi.stubGlobal("fetch", vi.fn(api.handler));
  setToken("test-token");
  const root = createRootRoute();
  const route = createRoute({
    getParentRoute: () => root,
    path: "/access",
    validateSearch: accessSearch,
    component: () => (
      <WorkspaceProvider fallback={() => null}>
        <AccessPage />
      </WorkspaceProvider>
    ),
  });
  const router = createRouter({
    routeTree: root.addChildren([route]),
    history: createMemoryHistory({ initialEntries: [`/access?tab=${tab}`] }),
  });
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return api;
}

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the authorization center", () => {
  it("says what a person may do and which grant allows it", async () => {
    await open("people");

    const permissions = await screen.findByRole("heading", { name: "Permissions" });
    const card = permissions.parentElement as HTMLElement;
    expect(within(card).getByText("task · read").closest("li")?.textContent).toContain(
      "viewer on the whole deployment: everyone who signs in holds it",
    );
    expect(within(card).getByText("change · review").closest("li")?.textContent).toContain(
      "no grant allows it",
    );
  });

  it("defines a role, gives it, shows the person what it allows, and takes it back", async () => {
    const user = userEvent.setup();
    const { writes } = await open("roles");

    await user.click(await screen.findByRole("button", { name: /Define role/ }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText("Name"), "reviewer");
    await user.click(within(dialog).getByLabelText("change · review"));
    await user.click(within(dialog).getByRole("button", { name: "Define role" }));
    await waitFor(() => expect(writes.map((w) => w.path)).toContain("/v1/roles"));
    expect(writes[0]?.body).toEqual({ name: "reviewer", description: "", permissions: [REVIEW] });
    await screen.findByText("reviewer");

    await user.click(screen.getByRole("button", { name: "Give role" }));
    const give = await screen.findByRole("dialog");
    await user.selectOptions(within(give).getByLabelText("Who"), ADA.id);
    await user.selectOptions(within(give).getByLabelText("Role"), "reviewer (custom)");
    await user.selectOptions(within(give).getByLabelText("On"), "project");
    await user.selectOptions(within(give).getByLabelText("Where"), PROJECT.id);
    await user.click(within(give).getByRole("button", { name: "Give role" }));
    await waitFor(() => expect(writes.map((w) => w.path)).toContain("/v1/role-bindings"));

    await user.click(screen.getByRole("tab", { name: "People" }));
    const card = (await screen.findByRole("heading", { name: "Permissions" }))
      .parentElement as HTMLElement;
    await waitFor(() =>
      expect(within(card).getByText("change · review").closest("li")?.textContent).toContain(
        "reviewer on Shop",
      ),
    );

    await user.click(screen.getByRole("tab", { name: "Who holds what" }));
    await user.click(await screen.findByRole("button", { name: /Take reviewer back from Ada/ }));
    await user.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Take back" }),
    );
    await waitFor(() => expect(writes.some((w) => w.method === "DELETE")).toBe(true));
    await screen.findByText(/No role is given explicitly/);
  });
});
