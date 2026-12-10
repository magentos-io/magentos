import { describe, expect, it } from "vitest";
import type { TaskListItem } from "@/gen/TaskListItem";
import { AGENT, TASK } from "@/testing/change-log";
import { leaseFractionLeft, leaseIsLive, leaseIsStuck, taskTone } from "./status";

describe("lease state", () => {
  const now = Date.parse("2026-11-11T13:00:00Z");
  const held = {
    holder_id: AGENT,
    epoch: 1,
    expires_at: "2026-11-11T13:02:30Z",
    holder_harness: null,
    holder_model: null,
    renewed_at: null,
  };
  const lapsed = { ...held, expires_at: "2026-11-11T12:59:00Z" };

  it("is live while claimed and unexpired, stuck once expired", () => {
    expect(leaseIsLive("claimed", held, now)).toBe(true);
    expect(leaseIsStuck("claimed", lapsed, now)).toBe(true);
    // A released lease keeps its row, but the task is ready again.
    expect(leaseIsStuck("ready", lapsed, now)).toBe(false);
    expect(leaseFractionLeft(held, 300, now)).toBeCloseTo(0.5);
  });

  it("shows a stuck task as stale", () => {
    const task: TaskListItem = {
      id: TASK,
      mrn: `mrn:io.magentos:task:${TASK}`,
      repository_id: TASK,
      title: "t",
      base_sha: "a".repeat(40),
      description: "",
      priority: 0,
      status: "claimed",
      version: 2,
      attempts: 1,
      max_attempts: 3,
      kind: "work",
      created_at: "2026-11-11T12:00:00Z",
      lease: lapsed,
    };

    expect(taskTone(task, now)).toBe("stale");
  });
});
