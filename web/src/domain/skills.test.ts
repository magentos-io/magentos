import { describe, expect, it } from "vitest";
import type { SkillFinding } from "@/gen/SkillFinding";
import { blocksApproval } from "./skills";

const finding = (severity: string): SkillFinding => ({ severity, message: "m", line: 1 });

describe("skills", () => {
  it("only a block keeps a skill from approval", () => {
    expect(blocksApproval([])).toBe(false);
    expect(blocksApproval([finding("warn")])).toBe(false);
    expect(blocksApproval([finding("warn"), finding("block")])).toBe(true);
  });
});
