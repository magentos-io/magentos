/** Skills as the console shows them: pure helpers (docs/SKILLS.md). */

import type { Scope } from "@/gen/Scope";
import type { SkillFinding } from "@/gen/SkillFinding";

export const SCOPE_LABELS: Record<Scope, string> = {
  tenant: "Tenant",
  organization: "Organization",
  project: "Project",
  repository: "Repository",
  agent: "Agent",
  user: "User",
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

/** A `key:` of a skill's front matter, when it has one. */
export function frontMatterField(body: string, key: "name" | "description"): string | null {
  const lines = body.split("\n");
  if (lines[0]?.trim() !== "---") return null;
  for (const line of lines.slice(1)) {
    if (line.trim() === "---") break;
    const match = new RegExp(`^${key}:\\s*["']?(.+?)["']?\\s*$`).exec(line);
    if (match) return match[1] ?? null;
  }
  return null;
}

/** The `name:` of a skill's front matter, when it has one. */
export function frontMatterName(body: string): string | null {
  return frontMatterField(body, "name");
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

/** How a skill reaches a place in the tree of assignments. */
export type Reach = "direct" | "inherited" | "none";

/**
 * Whether `assignments` reach a project, a repository, or an agent: directly,
 * or through the project it belongs to (a project's skills reach its
 * repositories and agents), or not at all. The server decides what a task
 * receives; this tells the operator what the assignments mean.
 */
export function reachOf(
  assignments: readonly { scope: Scope; scope_id: string }[],
  place: { scope: Scope; id: string; project: string },
): Reach {
  const held = (scope: Scope, id: string) =>
    assignments.some((assignment) => assignment.scope === scope && assignment.scope_id === id);
  if (held(place.scope, place.id)) return "direct";
  return place.scope !== "project" && held("project", place.project) ? "inherited" : "none";
}
