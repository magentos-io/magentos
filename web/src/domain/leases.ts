/**
 * A task's lease history, read back from its change log.
 *
 * A task has one lease row. A claim writes it with a new epoch, a renewal
 * moves its `expires_at`, and a release sets `expires_at` to the moment of
 * release, so each epoch is one span from its claim to its last expiry.
 */
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";

export type LeaseSpan = {
  epoch: number;
  holderId: string;
  start: number;
  end: number;
  renewals: number[];
};

function value(row: ChangeLogEntry["after"], name: string): unknown {
  return row && typeof row === "object" && !Array.isArray(row) ? row[name] : undefined;
}

/** The task's lease spans, oldest first, from its log entries in any order. */
export function leaseSpans(entries: ChangeLogEntry[]): LeaseSpan[] {
  const spans = new Map<number, LeaseSpan>();
  const leaseEntries = entries
    .filter((entry) => entry.table === "leases" && entry.after)
    .sort((a, b) => a.id - b.id);
  for (const entry of leaseEntries) {
    const epoch = Number(value(entry.after, "epoch"));
    const expires = Date.parse(String(value(entry.after, "expires_at")));
    const at = Date.parse(entry.occurred_at);
    if (!Number.isFinite(epoch) || !Number.isFinite(expires)) continue;
    const span = spans.get(epoch);
    if (!span) {
      spans.set(epoch, {
        epoch,
        holderId: String(value(entry.after, "holder_id") ?? ""),
        start: at,
        end: expires,
        renewals: [],
      });
      continue;
    }
    const previous = span.end;
    span.end = expires;
    // A renewal pushes the expiry later; a release pulls it to now.
    if (expires > previous) span.renewals.push(at);
  }
  return [...spans.values()].sort((a, b) => a.epoch - b.epoch);
}
