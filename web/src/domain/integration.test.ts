import { describe, expect, it } from "vitest";
import type { ChangeCheckResponse } from "@/gen/ChangeCheckResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import {
  approvalCount,
  approvalOutlook,
  checkLabel,
  checkState,
  checkTotals,
  reviewCommand,
} from "./integration";

const check = (status: string, conclusion: string | null): ChangeCheckResponse => ({
  name: "test",
  commit_sha: "b".repeat(40),
  app_slug: null,
  status,
  conclusion,
  completed_at: null,
  observed_at: "2026-11-11T13:00:00Z",
});

const integration = (verdicts: string[], required: number): ChangeIntegrationResponse => ({
  change_id: "0f3c1a2b-0000-4000-8000-000000000003",
  status: "validated",
  pull_request: null,
  checks: [],
  reviews: verdicts.map((verdict) => ({
    verdict,
    user_id: null,
    note: null,
    created_at: "2026-11-11T13:00:00Z",
  })),
  required_approvals: required,
  merge_method: "merge",
  merge_sha: null,
  outcome: null,
});

describe("checks", () => {
  it("passes on success, neutral, and skipped, and fails on any other conclusion", () => {
    for (const conclusion of ["success", "neutral", "skipped"]) {
      expect(checkState(check("completed", conclusion))).toBe("passed");
    }
    for (const conclusion of ["failure", "timed_out", "cancelled", "stale", null]) {
      expect(checkState(check("completed", conclusion))).toBe("failed");
    }
  });

  it("is pending until it completes, whatever it says so far", () => {
    expect(checkState(check("queued", null))).toBe("pending");
    expect(checkState(check("in_progress", null))).toBe("pending");
    expect(checkLabel(check("in_progress", null))).toBe("in progress");
    expect(checkLabel(check("completed", "success"))).toBe("success");
  });

  it("counts each state", () => {
    expect(
      checkTotals([
        check("completed", "success"),
        check("completed", "failure"),
        check("queued", null),
        check("completed", "neutral"),
      ]),
    ).toEqual({ passed: 2, failed: 1, pending: 1 });
  });
});

describe("approvals", () => {
  it("counts approvals only", () => {
    expect(approvalCount(integration(["approved", "rejected", "approved"], 2))).toBe(2);
  });

  it("says whether one more approval meets the policy", () => {
    expect(approvalOutlook(integration([], 1))).toEqual({
      have: 0,
      required: 1,
      afterApproval: 1,
      enough: true,
    });
    expect(approvalOutlook(integration(["approved"], 3)).enough).toBe(false);
    expect(approvalOutlook(integration(["approved", "approved"], 3)).enough).toBe(true);
  });
});

describe("reviewCommand", () => {
  const id = "00000000-0000-0000-0000-000000000000";

  it("names the CLI command, with the note quoted for a shell", () => {
    expect(reviewCommand("approve", id, null)).toBe(`magentos changes approve --change-id ${id}`);
    expect(reviewCommand("reject", id, "it's wrong")).toBe(
      `magentos changes reject --change-id ${id} --note 'it'\\''s wrong'`,
    );
  });
});
