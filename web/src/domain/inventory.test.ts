import { describe, expect, it } from "vitest";
import { inventorySearch } from "./inventory";

describe("inventorySearch", () => {
  it("knows instructions as a kind", () => {
    expect(inventorySearch({ kind: "instructions", tab: "create" })).toEqual({
      kind: "instructions",
      tab: "create",
    });
  });
  it("opens the list of skills by default", () => {
    expect(inventorySearch({})).toEqual({ kind: "skills", tab: "list" });
  });
  it("keeps what it knows and drops what it does not", () => {
    expect(inventorySearch({ kind: "guardrails", tab: "manage", id: "x" })).toEqual({
      kind: "guardrails",
      tab: "manage",
      id: "x",
    });
    expect(inventorySearch({ kind: "nope", tab: 3, id: "" })).toEqual({
      kind: "skills",
      tab: "list",
    });
  });
});
