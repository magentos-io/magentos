/**
 * What earlier attempts at a task taught, as `GET /v1/tasks/{id}` reports it
 * in `history`. The terminal console words it the same way
 * (`magentos-tui`, `ui/task.rs`).
 */
import type { TaskAttemptResponse } from "@/gen/TaskAttemptResponse";

/**
 * Why an attempt stopped, in a few words: the operator's last note, else the
 * checks that failed, else the worker's outcome. `null` when nothing is known.
 */
export function attemptReason(attempt: TaskAttemptResponse): string | null {
  const note = attempt.rejection_notes.at(-1);
  if (note !== undefined) return `rejected: ${note}`;
  if (attempt.failed_checks.length > 0) {
    return attempt.failed_checks.map((check) => `${check.name} ${check.conclusion}`).join(", ");
  }
  return attempt.outcome;
}
