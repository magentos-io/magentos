import { describe, expect, it } from "vitest";
import { AGENT, entry, lease } from "@/testing/change-log";
import { leaseSpans } from "./leases";

describe("leaseSpans", () => {
  it("makes one span per epoch, with renewals and the release", () => {
    const spans = leaseSpans([
      // Newest first, as the API pages them.
      lease(4, "2026-11-11T13:20:00Z", 2, "2026-11-11T13:20:00Z"), // release
      lease(3, "2026-11-11T13:12:00Z", 2, "2026-11-11T13:22:00Z"), // renewal
      lease(2, "2026-11-11T13:10:00Z", 2, "2026-11-11T13:15:00Z"), // claim epoch 2
      lease(1, "2026-11-11T13:00:00Z", 1, "2026-11-11T13:05:00Z"), // claim epoch 1
      entry({ id: 5, table: "tasks" }),
    ]);

    expect(spans.map((span) => span.epoch)).toEqual([1, 2]);
    expect(spans[1]?.renewals).toEqual([Date.parse("2026-11-11T13:12:00Z")]);
    expect(spans[1]?.end).toBe(Date.parse("2026-11-11T13:20:00Z"));
    expect(spans[0]?.holderId).toBe(AGENT);
  });
});
