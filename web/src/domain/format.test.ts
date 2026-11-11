import { describe, expect, it } from "vitest";
import { age, countdown, shortId, shortSha } from "./format";

describe("format", () => {
  it("abbreviates IDs, commits, ages and countdowns", () => {
    expect(shortId("TSK", "7f3a0000-0000-4000-8000-000000000000")).toBe("TSK-7F3A");
    expect(shortSha("5d0e7b2aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).toBe("5d0e7b2");
    expect(age("2026-11-11T12:28:00Z", Date.parse("2026-11-11T13:00:00Z"))).toBe("32m");
    expect(countdown("2026-11-11T13:08:04Z", Date.parse("2026-11-11T13:00:00Z"))).toBe("08:04");
    expect(countdown("2026-11-11T12:00:00Z", Date.parse("2026-11-11T13:00:00Z"))).toBe("00:00");
  });
});
