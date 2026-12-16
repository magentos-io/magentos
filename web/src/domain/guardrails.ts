/**
 * Guardrail trees, as the console edits them: pure helpers over the documents
 * the API validates (docs/GUARDRAILS.md). Rules stay in the Rust crates; the
 * console never decides whether a document is valid, it asks `validate`.
 */
import type { Condition } from "@/gen/Condition";
import type { Guardrail } from "@/gen/Guardrail";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import type { GuardrailSet } from "@/gen/GuardrailSet";
import type { NodeVerdict } from "@/gen/NodeVerdict";

/** A step into a tree: into `of`, and for a group, which child. */
export type Step = number | "of";

/** The kinds a node may take, in the order the builder offers them. */
export const NODE_KINDS = [
  "all",
  "any",
  "not",
  "path_matches",
  "ref_matches",
  "change_size_over",
  "actor_kind",
  "check_status",
] as const;
export type NodeKind = (typeof NODE_KINDS)[number];

export const NODE_LABELS: Record<NodeKind, string> = {
  all: "all of",
  any: "any of",
  not: "not",
  path_matches: "a changed path matches",
  ref_matches: "the target ref matches",
  change_size_over: "the change is larger than",
  actor_kind: "the actor is",
  check_status: "a check is",
};

/** A new node of `kind`, with values the API accepts. */
export function newNode(kind: NodeKind): Condition {
  switch (kind) {
    case "all":
    case "any":
      return { type: kind, of: [newNode("path_matches")] };
    case "not":
      return { type: "not", of: newNode("path_matches") };
    case "path_matches":
      return { type: "path_matches", pattern: "**" };
    case "ref_matches":
      return { type: "ref_matches", pattern: "refs/heads/main" };
    case "change_size_over":
      return { type: "change_size_over", files: 20 } as Condition;
    case "actor_kind":
      return { type: "actor_kind", is: "agent" };
    case "check_status":
      return { type: "check_status", name: "ci", is: "passed" };
  }
}

/** A new guardrail with a name not yet used in `set`. */
export function newGuardrail(set: GuardrailSet): Guardrail {
  const names = new Set(set.guardrails.map((guardrail) => guardrail.name));
  let number = set.guardrails.length + 1;
  while (names.has(`guardrail-${number}`)) number += 1;
  return {
    name: `guardrail-${number}`,
    description: "",
    moments: ["propose"],
    when: newNode("actor_kind"),
    // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
    then: { type: "warn" },
  } as Guardrail;
}

/** The guardrail with another effect. */
export function withEffect(guardrail: Guardrail, effect: Guardrail["then"]): Guardrail {
  // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
  return { ...guardrail, then: effect };
}

/** The steps of a node path such as `when.of[1].of`; `when` is the root. */
export function parsePath(path: string): Step[] {
  const steps: Step[] = [];
  for (const part of path.split(".").slice(1)) {
    const match = /^of(?:\[(\d+)\])?$/.exec(part);
    if (!match) throw new Error(`not a node path: ${path}`);
    steps.push("of");
    if (match[1] !== undefined) steps.push(Number(match[1]));
  }
  return steps;
}

/** The path of the child `index` of the node at `path`. */
export function childPath(path: string, index: number): string {
  return `${path}.of[${index}]`;
}

/** The path of the only child of the `not` at `path`. */
export function notChildPath(path: string): string {
  return `${path}.of`;
}

function childrenOf(node: Condition): Condition[] | null {
  return node.type === "all" || node.type === "any" ? node.of : null;
}

/** Replaces the node at `steps` with `replace(node)`; a result of `null`
 * removes it from its group. Returns a new tree, never mutating. */
export function editAt(
  root: Condition,
  steps: readonly Step[],
  replace: (node: Condition) => Condition | null,
): Condition {
  const [first, second, ...rest] = steps;
  if (first === undefined) {
    return replace(root) ?? root;
  }
  if (root.type === "not") {
    return { ...root, of: editAt(root.of, steps.slice(1), replace) };
  }
  const children = childrenOf(root);
  if (!children || typeof second !== "number") return root;
  if (rest.length === 0) {
    const next = replace(children[second] as Condition);
    const of =
      next === null
        ? children.filter((_, index) => index !== second)
        : children.map((child, index) => (index === second ? next : child));
    return { ...root, of } as Condition;
  }
  return {
    ...root,
    of: children.map((child, index) => (index === second ? editAt(child, rest, replace) : child)),
  } as Condition;
}

/** The node at `steps`. */
export function nodeAt(root: Condition, steps: readonly Step[]): Condition | null {
  let node: Condition = root;
  for (let index = 0; index < steps.length; index += 1) {
    const step = steps[index];
    if (step === "of" && node.type === "not") {
      node = node.of;
    } else if (step === "of" && childrenOf(node)) {
      const child = childrenOf(node)?.[steps[index + 1] as number];
      if (!child) return null;
      node = child;
      index += 1;
    } else {
      return null;
    }
  }
  return node;
}

/** What each node of one guardrail found, by path, from a simulation. */
export function resultsFor(
  decision: GuardrailDecisionResponse | null,
  name: string,
): Map<string, NodeVerdict> {
  const results = new Map<string, NodeVerdict>();
  const rule = decision?.rules.find((candidate) => candidate.name === name);
  for (const node of rule?.nodes ?? []) results.set(node.path, node.result);
  return results;
}

/** One line for a verdict. */
export function verdictSummary(decision: GuardrailDecisionResponse): string {
  const verdict = decision.verdict;
  switch (verdict.type) {
    case "allow":
      return "Allowed: no guardrail applies.";
    case "warn":
      return `Allowed, with a warning from ${verdict.guardrails.join(", ")}.`;
    case "require": {
      const needs: string[] = [];
      if (verdict.approvals > 0) needs.push(`${verdict.approvals} approval(s)`);
      if (verdict.humans > 0) needs.push(`${verdict.humans} from humans`);
      if (verdict.agents > 0) needs.push(`${verdict.agents} from agents`);
      if (verdict.checks.length > 0) needs.push(`the check(s) ${verdict.checks.join(", ")}`);
      return `Held until it has ${needs.join(" and ")}.`;
    }
    case "deny":
      return `Refused by ${verdict.guardrails.join(", ")}.`;
  }
}

/** The document as the text pane shows it. */
export function toText(set: GuardrailSet): string {
  return JSON.stringify(set, null, 2);
}

/** How deep and how big a tree is, for the editor's footer. */
export function treeStats(node: Condition): { depth: number; nodes: number } {
  if (node.type === "not") {
    const inner = treeStats(node.of);
    return { depth: inner.depth + 1, nodes: inner.nodes + 1 };
  }
  const children = childrenOf(node);
  if (!children) return { depth: 1, nodes: 1 };
  const stats = children.map(treeStats);
  return {
    depth: 1 + Math.max(0, ...stats.map((stat) => stat.depth)),
    nodes: 1 + stats.reduce((sum, stat) => sum + stat.nodes, 0),
  };
}

/** Starting points the wizard offers; each is a valid guardrail once named. */
export const GUARDRAIL_PRESETS: readonly {
  id: string;
  label: string;
  hint: string;
  build: () => Guardrail;
}[] = [
  {
    id: "protect-branch",
    label: "Protect a branch",
    hint: "Agents may not integrate into main",
    build: () =>
      ({
        name: "protect-main",
        description: "Agents never integrate into main on their own.",
        moments: ["integrate"],
        when: {
          type: "all",
          of: [
            { type: "ref_matches", pattern: "refs/heads/main" },
            { type: "actor_kind", is: "agent" },
          ],
        },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "deny" },
      }) as Guardrail,
  },
  {
    id: "review-paths",
    label: "Review sensitive paths",
    hint: "A person approves changes to a directory",
    build: () =>
      ({
        name: "review-sensitive-paths",
        description: "Changes under infra/ need one approval.",
        moments: ["propose"],
        when: { type: "path_matches", pattern: "infra/**" },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "require_approval", approvals: 1 },
      }) as Guardrail,
  },
  {
    id: "limit-size",
    label: "Limit change size",
    hint: "Warn when a change touches many files",
    build: () =>
      ({
        name: "large-change",
        description: "Warn about changes of more than 20 files.",
        moments: ["propose"],
        when: { type: "change_size_over", files: 20 },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "warn" },
      }) as Guardrail,
  },
  {
    id: "require-ci",
    label: "Require a passing check",
    hint: "Integration waits for CI",
    build: () =>
      ({
        name: "require-ci",
        description: "Nothing integrates before ci has passed.",
        moments: ["integrate"],
        when: { type: "not", of: { type: "check_status", name: "ci", is: "passed" } },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "deny" },
      }) as Guardrail,
  },
];

/** Why `added` cannot join `existing`: a name already used, or `null`. */
export function nameClash(existing: GuardrailSet, added: readonly Guardrail[]): string | null {
  const used = new Set(existing.guardrails.map((guardrail) => guardrail.name));
  for (const guardrail of added) {
    if (used.has(guardrail.name)) return `A guardrail named ${guardrail.name} already exists.`;
    used.add(guardrail.name);
  }
  return null;
}
