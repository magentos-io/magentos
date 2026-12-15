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

/** How a skill gets into the catalogue, in the order the wizard offers them. */
export const SKILL_SOURCES = [
  { id: "write", label: "Write it", hint: "Start from a template in the editor" },
  { id: "paste", label: "Paste text", hint: "A SKILL.md you already have" },
  { id: "upload", label: "Upload a file", hint: "A SKILL.md or .txt from your computer" },
  { id: "import", label: "Import from a repository", hint: "A skill folder, read at a commit" },
] as const;
export type SkillSource = (typeof SKILL_SOURCES)[number]["id"];

export const SKILL_TEMPLATE =
  "---\nname: my-skill\ndescription: What this is for.\n---\n# My skill\n";

/** The `name:` of a skill's front matter, when it has one. */
export function frontMatterName(body: string): string | null {
  const lines = body.split("\n");
  if (lines[0]?.trim() !== "---") return null;
  for (const line of lines.slice(1)) {
    if (line.trim() === "---") break;
    const match = /^name:\s*["']?([^"'\n]+?)["']?\s*$/.exec(line);
    if (match) return match[1] ?? null;
  }
  return null;
}

/** A file name without its extension: `review.skill.md` gives `review.skill`. */
export function nameFromFile(file: string): string {
  return file.replace(/\.[^.]*$/, "");
}

/** What keeps the content step from going on, or `null`. The API still decides. */
export function skillProblem(
  source: SkillSource,
  fields: { name: string; body: string; repository: string },
): string | null {
  if (source === "import") {
    return /^[^/\s]+\/[^/\s]+$/.test(fields.repository.trim())
      ? null
      : "Name the repository as owner/name.";
  }
  if (fields.name.trim() === "") return "A skill needs a name.";
  if (fields.body.trim() === "") return "A skill needs text.";
  return null;
}
