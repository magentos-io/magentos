// @vitest-environment jsdom
/**
 * A change's verification, followed as the agents work: the checks of the test
 * appear as they end, and the reviews count toward the quorum. The component
 * and the real query run against a fake API whose answer moves between asks.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setToken } from "@/api/session";
import type { ChangeVerificationResponse } from "@/gen/ChangeVerificationResponse";
import { ChangeVerification } from "./ChangeVerification";

const SETTINGS = {
  agent_reviewers: 2,
  quorum: 2,
  human_approvals: 0,
  tests: true,
  container_required: false,
};

function answer(overrides: Partial<ChangeVerificationResponse>): ChangeVerificationResponse {
  return {
    settings: SETTINGS,
    state: "pending",
    missing: [],
    findings: [],
    tests: [],
    reviews: [],
    ...overrides,
  };
}

const check = (name: string, status: "running" | "passed" | "failed", tail = "") => ({
  name,
  status,
  tail,
  duration_ms: 1000,
});

function render_(response: () => ChangeVerificationResponse) {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      async () =>
        new Response(JSON.stringify(response()), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        }),
    ),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <ChangeVerification changeId="c1" open={false} />
    </QueryClientProvider>,
  );
}

describe("change verification", () => {
  beforeEach(() => {
    sessionStorage.clear();
    setToken("operator-token");
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("shows each check of the test with its mark, and where it ran", async () => {
    render_(() =>
      answer({
        missing: ["the test to finish", "2 approval(s)"],
        tests: [
          {
            task_id: "t1",
            agent_id: null,
            commit_sha: "b".repeat(40),
            container: true,
            checks: [
              check("fmt", "passed"),
              check("clippy", "failed", "unused variable"),
              check("test", "running"),
            ],
            updated_at: "2026-01-01T00:00:00Z",
          },
        ],
      }),
    );

    expect(await screen.findByText("✓ fmt")).toBeTruthy();
    expect(screen.getByText("✗ clippy").getAttribute("title")).toBe("unused variable");
    expect(screen.getByText("… test")).toBeTruthy();
    expect(screen.getByText("in a container")).toBeTruthy();
    expect(screen.getByText("0 of 2 approvals")).toBeTruthy();
    expect(screen.getByText("waiting for the test to finish, 2 approval(s)")).toBeTruthy();
  });

  it("counts approvals and lists what a reviewer found", async () => {
    render_(() =>
      answer({
        state: "failed",
        findings: ["agent asked for changes"],
        reviews: [
          {
            reviewer_kind: "agent",
            reviewer_id: "a1",
            approved: true,
            commit_sha: "b".repeat(40),
            findings: [],
            note: null,
            created_at: "2026-01-01T00:00:00Z",
          },
          {
            reviewer_kind: "agent",
            reviewer_id: "a2",
            approved: false,
            commit_sha: "b".repeat(40),
            findings: ["src/lib.rs:42 divides by zero"],
            note: null,
            created_at: "2026-01-01T00:01:00Z",
          },
        ],
      }),
    );

    expect(await screen.findByText("1 of 2 approvals")).toBeTruthy();
    expect(screen.getByText("✓ approved")).toBeTruthy();
    expect(screen.getByText("✗ asked for changes")).toBeTruthy();
    expect(screen.getByText("src/lib.rs:42 divides by zero")).toBeTruthy();
    expect(screen.getByText("failed").getAttribute("data-state")).toBe("failed");
  });

  it("says nothing for a change that asks nothing of agents", async () => {
    const { container } = render_(() =>
      answer({ settings: { ...SETTINGS, agent_reviewers: 0, tests: false } }),
    );

    await waitFor(() => expect(fetch).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container.textContent).toBe("");
  });
});
