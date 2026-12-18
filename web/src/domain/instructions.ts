/**
 * Instructions as the console shows them: pure helpers (docs/INSTRUCTIONS.md).
 * The API decides what a task receives; these only say it in words.
 */
import type { InstructionScope } from "@/gen/InstructionScope";
import type { ScopeInstruction } from "@/gen/ScopeInstruction";

export const INSTRUCTION_SCOPE_LABELS: Record<InstructionScope, string> = {
  organization: "organization",
  project: "project",
  repository: "repository",
  agent: "agent",
};

/** The rule of names, as the API checks it: the heading of the block. */
const NAME = /^[a-z](-?[a-z0-9])*$/;
export const MAX_INSTRUCTION_BODY_BYTES = 16 * 1024;

/** What keeps a new instruction from being sent, or `null`. The API still decides. */
export function instructionProblem(fields: { name: string; body: string }): string | null {
  const name = fields.name.trim();
  if (name === "") return "An instruction needs a name.";
  if (name.length > 64 || !NAME.test(name)) {
    return "A name is lowercase letters, digits, and single hyphens, starting with a letter.";
  }
  if (fields.body.trim() === "") return "An instruction needs text.";
  if (new TextEncoder().encode(fields.body).length > MAX_INSTRUCTION_BODY_BYTES) {
    return "An instruction is at most 16 KiB.";
  }
  return null;
}

/** One badge of a block in a scope's view. */
export type Badge = { label: string; tone: "here" | "inherited" | "replaces" | "locked" };

/**
 * The badges of a block: where it comes from, what it replaces, whether it is
 * locked. `nameOf` gives a node's name when the console knows it.
 */
export function badgesOf(
  entry: ScopeInstruction,
  nameOf: (scope: InstructionScope, id: string) => string | null = () => null,
): Badge[] {
  const where = (scope: InstructionScope, id: string) => {
    const name = nameOf(scope, id);
    return name ? `${INSTRUCTION_SCOPE_LABELS[scope]} ${name}` : INSTRUCTION_SCOPE_LABELS[scope];
  };
  const badges: Badge[] = [
    entry.origin === "defined_here"
      ? { label: "Defined here", tone: "here" }
      : { label: `Inherited from ${where(entry.scope, entry.scope_id)}`, tone: "inherited" },
  ];
  if (entry.replaces) {
    badges.push({
      label: `Replaces the one of ${where(entry.replaces.scope, entry.replaces.scope_id)}`,
      tone: "replaces",
    });
  }
  if (entry.locked) badges.push({ label: "Locked", tone: "locked" });
  return badges;
}

/** How full the preamble is: a share from 0 to 1, and whether it is over. */
export function gauge(rendered: number, limit: number): { share: number; over: boolean } {
  if (limit <= 0) return { share: 1, over: rendered > 0 };
  return { share: Math.min(1, rendered / limit), over: rendered > limit };
}

/** Bytes as people read them: `512 B`, `12.5 KiB`. */
export function kibibytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const value = bytes / 1024;
  return `${Number.isInteger(value) ? value : value.toFixed(1)} KiB`;
}

/** How an instruction reaches a node of the tree of assignments. */
export type InstructionReach = "direct" | "inherited" | "none";

/**
 * Whether `assignments` reach a node: directly, or through a node above it
 * (the organization reaches everything, a project its repositories and agents).
 */
export function instructionReach(
  assignments: readonly { scope: InstructionScope; scope_id: string }[],
  place: { scope: InstructionScope; id: string; project?: string; organization: string },
): InstructionReach {
  const held = (scope: InstructionScope, id: string | undefined) =>
    id !== undefined &&
    assignments.some((assignment) => assignment.scope === scope && assignment.scope_id === id);
  if (held(place.scope, place.id)) return "direct";
  if (place.scope !== "organization" && held("organization", place.organization)) {
    return "inherited";
  }
  if ((place.scope === "repository" || place.scope === "agent") && held("project", place.project)) {
    return "inherited";
  }
  return "none";
}
