/** Change log rows for tests, with only what each test cares about set. */
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";

export const TASK = "0f3c1a2b-0000-4000-8000-000000000001";
export const AGENT = "5d2b0000-0000-4000-8000-000000000002";

export function entry(overrides: Partial<ChangeLogEntry>): ChangeLogEntry {
  return {
    id: 1,
    occurred_at: "2026-11-11T13:00:00Z",
    transaction_id: 10,
    table: "tasks",
    record_key: TASK,
    change: "update",
    resources: [TASK],
    actor_kind: "agent",
    actor: AGENT,
    request_id: null,
    operation: null,
    before: null,
    after: null,
    delta: {},
    ...overrides,
  };
}

export function lease(id: number, at: string, epoch: number, expires: string): ChangeLogEntry {
  return entry({
    id,
    occurred_at: at,
    table: "leases",
    record_key: `task,${TASK}`,
    after: { resource_id: TASK, holder_id: AGENT, epoch, expires_at: expires },
  });
}
