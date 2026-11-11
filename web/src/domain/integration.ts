/**
 * How the console reads a change's integration: the checks the worker
 * observed, the verdicts given, and the policy they are weighed against. The
 * worker and the API decide when a change merges; these only describe it.
 */
import type { ChangeCheckResponse } from "@/gen/ChangeCheckResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";

export type CheckState = "passed" | "failed" | "pending";

/** Conclusions of a completed check that do not hold a merge back. */
const PASSING = ["success", "neutral", "skipped"];

export function checkState(check: ChangeCheckResponse): CheckState {
  if (check.status !== "completed") return "pending";
  return check.conclusion !== null && PASSING.includes(check.conclusion) ? "passed" : "failed";
}

/** What a check says in a line: its conclusion once done, else where it is. */
export function checkLabel(check: ChangeCheckResponse): string {
  return check.conclusion ?? check.status.replace(/_/g, " ");
}

export function checkTotals(checks: ChangeCheckResponse[]): Record<CheckState, number> {
  const totals: Record<CheckState, number> = { passed: 0, failed: 0, pending: 0 };
  for (const check of checks) totals[checkState(check)] += 1;
  return totals;
}

/** Approvals given so far; a rejection ends the change, so it is not counted. */
export function approvalCount(integration: ChangeIntegrationResponse): number {
  return integration.reviews.filter((review) => review.verdict === "approved").length;
}

export type Outlook = {
  have: number;
  required: number;
  /** Approvals once this operator's is added. */
  afterApproval: number;
  /** Whether the repository's policy would have its approvals then. */
  enough: boolean;
};

/** Where the approvals stand, and where one more would leave them. */
export function approvalOutlook(integration: ChangeIntegrationResponse): Outlook {
  const have = approvalCount(integration);
  const required = integration.required_approvals;
  return { have, required, afterApproval: have + 1, enough: have + 1 >= required };
}

/** `text` in single quotes, safe to paste into a POSIX shell. */
function quoted(text: string): string {
  return `'${text.replace(/'/g, "'\\''")}'`;
}

/** The `magentos` command that makes the same request as a review, for a
 * shell; magentos_ops::Operation::command writes the same one. */
export function reviewCommand(
  verb: "approve" | "reject",
  changeId: string,
  note: string | null,
): string {
  const base = `magentos changes ${verb} --change-id ${changeId}`;
  return note ? `${base} --note ${quoted(note)}` : base;
}
