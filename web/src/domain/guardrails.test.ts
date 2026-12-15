import { describe, expect, it } from "vitest";
import type { Condition } from "@/gen/Condition";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import {
  childPath,
  editAt,
  newGuardrail,
  newNode,
  nodeAt,
  parsePath,
  resultsFor,
  treeStats,
  verdictSummary,
} from "./guardrails";

const tree: Condition = {
  type: "all",
  of: [
    { type: "path_matches", pattern: "infra/**" },
    { type: "not", of: { type: "actor_kind", is: "operator" } },
  ],
};

describe("guardrail trees", () => {
  it("reads node paths", () => {
    expect(parsePath("when")).toEqual([]);
    expect(parsePath("when.of[1].of")).toEqual(["of", 1, "of"]);
    expect(childPath("when", 2)).toBe("when.of[2]");
    expect(() => parsePath("when.x")).toThrow();
  });

  it("finds and edits a node without changing the original", () => {
    const steps = parsePath("when.of[1].of");
    expect(nodeAt(tree, steps)).toEqual({ type: "actor_kind", is: "operator" });
    const edited = editAt(tree, steps, () => newNode("ref_matches"));
    expect(nodeAt(edited, steps)?.type).toBe("ref_matches");
    expect(nodeAt(tree, steps)?.type).toBe("actor_kind");
  });

  it("removes a child from its group", () => {
    const removed = editAt(tree, parsePath("when.of[0]"), () => null);
    expect(treeStats(removed).nodes).toBe(3);
  });

  it("counts depth and nodes", () => {
    expect(treeStats(tree)).toEqual({ depth: 3, nodes: 4 });
  });

  it("names a new guardrail without clashing", () => {
    const set = { guardrails: [{ ...newGuardrail({ guardrails: [] }), name: "guardrail-2" }] };
    expect(newGuardrail(set).name).toBe("guardrail-3");
  });

  it("reads node results and summarises verdicts", () => {
    const decision = {
      verdict: { type: "deny", guardrails: ["a"] },
      rules: [
        {
          name: "a",
          evaluated: true,
          applied: true,
          nodes: [{ path: "when", kind: "all", result: "matched" }],
        },
      ],
    } as GuardrailDecisionResponse;
    expect(resultsFor(decision, "a").get("when")).toBe("matched");
    expect(resultsFor(null, "a").size).toBe(0);
    expect(verdictSummary(decision)).toBe("Refused by a.");
  });
});
