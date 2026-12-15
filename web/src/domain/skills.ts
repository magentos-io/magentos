/** Skills as the console shows them: pure helpers (docs/SKILLS.md). */
import type { SkillFinding } from "@/gen/SkillFinding";
import type { SkillScope } from "@/gen/SkillScope";

export const SCOPE_LABELS: Record<SkillScope, string> = {
  project: "Project",
  repository: "Repository",
  agent: "Agent",
};

/** Whether a scan keeps a skill from being approved. The API decides; this
 * only keeps the button off when it would be refused. */
export function blocksApproval(findings: readonly SkillFinding[]): boolean {
  return findings.some((finding) => finding.severity === "block");
}
