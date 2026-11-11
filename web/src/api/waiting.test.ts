import { describe, expect, it } from "vitest";
import { waitKey } from "@/domain/attention";
import { currentWaits, stopWaiting, waitForLease } from "./waiting";

// No browser storage in the test environment: the choices live in memory,
// which is also what the page does when storage is blocked.
describe("waiting for a lease", () => {
  const now = Date.parse("2026-11-11T13:00:00Z");

  it("holds a choice until its lease lapses, then forgets it", () => {
    waitForLease("task-a", 2, now + 60_000, now);

    expect(currentWaits(now)).toEqual(new Set([waitKey("task-a", 2)]));
    expect(currentWaits(now + 60_000)).toEqual(new Set());
  });

  it("names a lease by task and epoch, so a later lease is not hidden", () => {
    waitForLease("task-b", 1, now + 60_000, now);

    expect(currentWaits(now).has(waitKey("task-b", 2))).toBe(false);
  });

  it("does not repeat a choice made twice, and can take one back", () => {
    waitForLease("task-c", 1, now + 60_000, now);
    waitForLease("task-c", 1, now + 90_000, now);
    expect([...currentWaits(now)].filter((key) => key.startsWith("task-c"))).toHaveLength(1);

    stopWaiting("task-c", 1);
    expect(currentWaits(now).has(waitKey("task-c", 1))).toBe(false);
  });
});
