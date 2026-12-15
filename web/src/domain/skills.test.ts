import { describe, expect, it } from "vitest";
import type { SkillFinding } from "@/gen/SkillFinding";
import { blocksApproval, countByScope, frontMatterField, reachOf, skillMatches } from "./skills";

const finding = (severity: string): SkillFinding => ({ severity, message: "m", line: 1 });

describe("skills", () => {
  it("only a block keeps a skill from approval", () => {
    expect(blocksApproval([])).toBe(false);
    expect(blocksApproval([finding("warn")])).toBe(false);
    expect(blocksApproval([finding("warn"), finding("block")])).toBe(true);
  });
});

describe("front matter and filters", () => {
  const body = "---\nname: review\ndescription: Reviews a change.\n---\n# x";
  it("reads name and description", () => {
    expect(frontMatterField(body, "name")).toBe("review");
    expect(frontMatterField(body, "description")).toBe("Reviews a change.");
    expect(frontMatterField("# no front matter", "name")).toBeNull();
  });
  it("filters by status and by text", () => {
    const skill = { name: "Review", description: "checks diffs", status: "draft" };
    expect(skillMatches(skill, "", "all")).toBe(true);
    expect(skillMatches(skill, "DIFF", "draft")).toBe(true);
    expect(skillMatches(skill, "", "approved")).toBe(false);
    expect(skillMatches(skill, "zzz", "all")).toBe(false);
  });
});

describe("reachOf", () => {
  const held = [
    { scope: "project" as const, scope_id: "p1" },
    { scope: "agent" as const, scope_id: "a2" },
  ];
  it("tells direct, inherited and none apart", () => {
    expect(reachOf(held, { scope: "project", id: "p1", project: "p1" })).toBe("direct");
    expect(reachOf(held, { scope: "repository", id: "r1", project: "p1" })).toBe("inherited");
    expect(reachOf(held, { scope: "agent", id: "a2", project: "p2" })).toBe("direct");
    expect(reachOf(held, { scope: "agent", id: "a3", project: "p2" })).toBe("none");
    expect(reachOf(held, { scope: "project", id: "p2", project: "p2" })).toBe("none");
  });
  it("counts by scope", () => {
    expect(countByScope(held)).toEqual({ project: 1, repository: 0, agent: 1 });
  });
});
