// @vitest-environment jsdom
/** The role switches of an agent set and remove the tag that opts it in. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "@/api/client";
import { AgentRoles, roleTag } from "./AgentRoles";

vi.mock("@/api/client", () => ({
  api: { put: vi.fn().mockResolvedValue({}), delete: vi.fn().mockResolvedValue({}) },
  describeError: (error: unknown) => String(error),
}));
const offered = vi.hoisted(() => ({ value: true }));
vi.mock("@/workspace/context", () => ({
  useWorkspace: () => ({ offers: () => offered.value }),
}));

const ID = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

function show(tags: { key: string; value: string }[] | undefined) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AgentRoles agentId={ID} agentName="claude-1" tags={tags as never} />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  offered.value = true;
  vi.clearAllMocks();
});

describe("AgentRoles", () => {
  it("opts an agent in to reviews by setting the role tag", async () => {
    show([]);
    await userEvent.click(screen.getByRole("checkbox", { name: "Reviews changes" }));
    await waitFor(() => expect(api.put).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.put).mock.calls[0]?.[0]).toBe(
      `/v1/tags/agent/${ID}/io.magentos.agent.label.role.review`,
    );
  });

  it("opts it out by removing the tag, and shows the roles it has", async () => {
    show([{ key: roleTag("test"), value: "" }]);
    const tests = screen.getByRole("checkbox", { name: "Takes tests" }) as HTMLInputElement;
    expect(tests.checked).toBe(true);
    expect(
      (screen.getByRole("checkbox", { name: "Reviews changes" }) as HTMLInputElement).checked,
    ).toBe(false);
    await userEvent.click(tests);
    await waitFor(() => expect(api.delete).toHaveBeenCalledTimes(1));
  });

  it("is read-only while tags load or when the caller cannot write them", () => {
    show(undefined);
    expect(screen.getByRole("checkbox", { name: "Takes tests" })).toHaveProperty("disabled", true);
    cleanup();
    offered.value = false;
    show([]);
    expect(screen.getByRole("checkbox", { name: "Reviews changes" })).toHaveProperty(
      "disabled",
      true,
    );
  });
});
