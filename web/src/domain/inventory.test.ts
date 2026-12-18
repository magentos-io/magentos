import { describe, expect, it } from "vitest";
import { inventorySearch, matches, scanMarks, stageOf } from "./inventory";

describe("inventorySearch", () => {
  it("opens the skills by default", () => {
    expect(inventorySearch({})).toEqual({ kind: "skills" });
  });
  it("keeps what it knows and drops what it does not", () => {
    expect(inventorySearch({ kind: "guardrails", id: "x", panel: "try" })).toEqual({
      kind: "guardrails",
      id: "x",
      panel: "try",
    });
    expect(inventorySearch({ kind: "nope", id: "", panel: 3 })).toEqual({ kind: "skills" });
  });
  it("reads the addresses of the former tabs", () => {
    expect(inventorySearch({ kind: "instructions", tab: "create" })).toEqual({
      kind: "instructions",
      id: "new",
    });
    expect(inventorySearch({ kind: "skills", tab: "manage" })).toEqual({ kind: "skills" });
    expect(inventorySearch({ kind: "skills", tab: "create", id: "x" })).toEqual({
      kind: "skills",
      id: "x",
    });
  });
});

describe("stageOf", () => {
  it("follows a text from draft to agents", () => {
    expect(stageOf({ status: "draft" }, 3)).toBe("draft");
    expect(stageOf({ status: "approved" }, 0)).toBe("approved");
    expect(stageOf({ status: "approved" }, 1)).toBe("delivered");
  });
});

describe("scanMarks", () => {
  it("shades a line once, a block over a warning", () => {
    expect(
      scanMarks([
        { line: 2, severity: "warn" },
        { line: 2, severity: "block" },
        { line: 4, severity: "warn" },
        { line: null, severity: "block" },
      ]),
    ).toEqual({ 2: "block", 4: "warn" });
  });
});

describe("matches", () => {
  it("filters by status and by name or description", () => {
    const item = { name: "Review", description: "checks diffs", status: "draft" };
    expect(matches(item, "", "all")).toBe(true);
    expect(matches(item, "DIFF", "draft")).toBe(true);
    expect(matches(item, "", "approved")).toBe(false);
    expect(matches(item, "zzz", "all")).toBe(false);
    expect(matches({ name: "rule" }, "ru", "all")).toBe(true);
  });
});
