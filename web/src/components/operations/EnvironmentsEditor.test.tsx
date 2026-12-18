// @vitest-environment jsdom
/**
 * The environments editor, walked as an operator does: the real workspace
 * provider and queries run against a fake API that keeps state, so what a
 * step creates is what the next list answers.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import { WorkspaceProvider } from "@/workspace/context";
import { EnvironmentsEditor } from "./EnvironmentsEditor";

vi.mock("@/api/live", () => ({ startLive: () => {}, stopLive: () => {} }));

type Environment = {
  name: string;
  agent_variables: string;
  agent_secrets: string;
  revision: number;
  [k: string]: unknown;
};
type Variable = { name: string; value: string; environment: string | null; [k: string]: unknown };

function fakeApi() {
  const environments: Environment[] = [];
  const variables: Variable[] = [];
  const writes: { method: string; path: string; body: unknown }[] = [];
  const json = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const handler = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (method === "GET") {
      if (url.pathname === "/v1/me") {
        return json({
          principal: { kind: "operator" },
          server_version: "test",
          capabilities: ["io.magentos.environment.manage"],
        });
      }
      if (url.pathname === "/v1/projects/p1/environments") return json({ environments });
      if (url.pathname === "/v1/projects/p1/variables") return json({ variables });
      return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
    }
    writes.push({ method, path: url.pathname + url.search, body });
    const environmentMatch = url.pathname.match(/^\/v1\/projects\/p1\/environments\/([a-z-]+)$/);
    if (environmentMatch && method === "PUT") {
      const name = environmentMatch[1] as string;
      const existing = environments.find((environment) => environment.name === name);
      if (existing) {
        Object.assign(existing, body, { revision: existing.revision + 1 });
        return json(existing);
      }
      const created = {
        name,
        agent_variables: "none",
        agent_secrets: "none",
        revision: 1,
        ...body,
      };
      environments.push(created);
      return json(created);
    }
    const variableMatch = url.pathname.match(/^\/v1\/projects\/p1\/variables\/([A-Z_]+)$/);
    if (variableMatch && method === "PUT") {
      const created = {
        name: variableMatch[1] as string,
        value: body.value,
        environment: url.searchParams.get("environment"),
      };
      variables.push(created);
      return json(created);
    }
    return json({ code: "NOT_FOUND", message: url.pathname, retryable: false }, 404);
  };
  return { handler, writes, environments, variables };
}

function renderEditor() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <WorkspaceProvider fallback={() => <p>loading</p>}>
        <EnvironmentsEditor scope="projects" ownerId="p1" />
      </WorkspaceProvider>
    </QueryClientProvider>,
  );
}

describe("environments editor", () => {
  let api: ReturnType<typeof fakeApi>;
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
    api = fakeApi();
    vi.stubGlobal("fetch", vi.fn(api.handler));
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("creates an environment closed to agents, then a variable in it", async () => {
    const user = userEvent.setup();
    renderEditor();

    await user.type(await screen.findByLabelText("New environment"), "test");
    await user.click(screen.getByRole("button", { name: "Create environment" }));
    await user.click(await screen.findByRole("button", { name: "Save" }));

    // The list shows it, closed to agents.
    const variablesAccess = await screen.findByLabelText("Agent access to variables of test");
    expect((variablesAccess as HTMLSelectElement).value).toBe("none");

    await user.type(screen.getByLabelText("Variable"), "rust_log");
    await user.type(screen.getByLabelText("Value"), "debug");
    await user.selectOptions(screen.getByLabelText("Environment"), "test");
    await user.click(screen.getByRole("button", { name: "Save variable" }));
    await user.click(await screen.findByRole("button", { name: "Save" }));

    await waitFor(() => expect(api.variables).toHaveLength(1));
    expect(api.writes.at(-1)).toMatchObject({
      method: "PUT",
      path: "/v1/projects/p1/variables/RUST_LOG?environment=test",
      body: { value: "debug" },
    });
    expect(await screen.findByText("debug")).toBeTruthy();
  });

  it("asks before opening an environment to agents", async () => {
    api.environments.push({
      name: "test",
      agent_variables: "none",
      agent_secrets: "none",
      revision: 1,
    });
    const user = userEvent.setup();
    renderEditor();

    await user.selectOptions(
      await screen.findByLabelText("Agent access to variables of test"),
      "read",
    );
    // Nothing is sent until the dialog is confirmed.
    expect(api.writes).toHaveLength(0);
    await user.click(await screen.findByRole("button", { name: "Save" }));

    await waitFor(() => expect(api.writes).toHaveLength(1));
    expect(api.writes[0]).toMatchObject({
      path: "/v1/projects/p1/environments/test",
      body: { agent_variables: "read" },
    });
  });
});
