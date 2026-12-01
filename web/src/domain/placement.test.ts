import { describe, expect, it } from "vitest";
import type { RunnerHostAvailability } from "@/gen/RunnerHostAvailability";
import {
  costTerms,
  costTotal,
  minutes,
  offerSummary,
  requirementName,
  slotSummary,
} from "./placement";

const cost = { start_delay: 3, cold_start: 0, failure: 5, load: 2.5, cost: 0, rules: -20 };

describe("placement", () => {
  it("names a requirement by its kind and name", () => {
    expect(requirementName("io.magentos.task.requires.capacity.memory")).toBe("capacity.memory");
    expect(requirementName("requires.gpu")).toBe("label.gpu");
  });

  it("sums a cost and lists the terms that count, largest first", () => {
    expect(costTotal(cost)).toBe(-9.5);
    expect(minutes(costTotal(cost))).toBe("-9.5 min");
    expect(costTerms(cost)).toEqual([
      "rules -20.0 min",
      "failure 5.0 min",
      "wait 3.0 min",
      "load 2.5 min",
    ]);
  });

  it("summarises a host's slots and its offer", () => {
    expect(slotSummary(null)).toBe("no fresh report");
    const report = {
      reported_at: "2026-12-01T00:00:00Z",
      slots: [{ agent_id: "a", task_id: "t", busy_until: null }, { agent_id: "b" }],
      free_capacity: {},
      warm_repositories: [],
    } as unknown as RunnerHostAvailability;
    expect(slotSummary(report)).toBe("1 of 2 busy");
    expect(offerSummary({})).toBe("any task");
    expect(offerSummary({ min_priority: 10, warm_only: true, max_wait_seconds: 120 })).toBe(
      "priority ≥ 10 · warm only · waits ≤ 120s",
    );
  });
});
