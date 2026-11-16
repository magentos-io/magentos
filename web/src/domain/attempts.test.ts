import { describe, expect, it } from "vitest";
import type { TaskAttemptResponse } from "@/gen/TaskAttemptResponse";
import { attemptReason } from "./attempts";

const attempt = (over: Partial<TaskAttemptResponse> = {}): TaskAttemptResponse => ({
  change_id: "00000000-0000-0000-0000-000000000000",
  lease_epoch: 1,
  agent_model: null,
  branch: "magentos/t-e1",
  result_sha: "b".repeat(40),
  status: "rejected",
  created_at: "2026-11-16T10:00:00Z",
  outcome: "check test failed",
  failed_checks: [],
  rejection_notes: [],
  ...over,
});

describe("attemptReason", () => {
  it("prefers the operator's note, then the failed checks, then the outcome", () => {
    expect(attemptReason(attempt())).toBe("check test failed");
    const failed = [{ name: "test", conclusion: "failure" }];
    expect(attemptReason(attempt({ failed_checks: failed }))).toBe("test failure");
    expect(
      attemptReason(attempt({ failed_checks: failed, rejection_notes: ["old", "keeps the API"] })),
    ).toBe("rejected: keeps the API");
    expect(attemptReason(attempt({ outcome: null }))).toBeNull();
  });
});
