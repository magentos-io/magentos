/**
 * What analytics says about the inventory: how often each skill was handed to
 * an agent and how those attempts ended, and how often each guardrail and each
 * node of its tree was looked at and held. Pure: the queries to ask and the
 * reading of the answers; the screens fetch.
 */

import { type Group, groups, groupsBy, lastDays, ratio } from "@/domain/analytics";
import type { Filter } from "@/gen/Filter";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import type { Scope } from "@/gen/Scope";

/** The days the inventory looks back over. */
export const USAGE_DAYS = 30;

/** Judgements a node needs before "never held" or "always held" is a finding. */
export const MIN_JUDGEMENTS = 20;

export type SkillUsage = {
  deliveries: number;
  integrated: number;
  /** Share of the attempts it was delivered to that were integrated; null when none has ended. */
  integratedShare: number | null;
  /** Median seconds of those attempts. */
  medianSeconds: number | null;
};

const SKILL_METRICS = [
  "skill.deliveries",
  "skill.integrated_deliveries",
  "skill.attempt_duration_p50",
];

const usageOf = (values: Group["values"]): SkillUsage => ({
  deliveries: values["skill.deliveries"] ?? 0,
  integrated: values["skill.integrated_deliveries"] ?? 0,
  integratedShare: ratio(values["skill.integrated_deliveries"], values["skill.deliveries"]),
  medianSeconds: values["skill.attempt_duration_p50"] ?? null,
});

/** Skills cut by name, or by version when one `skill` is asked about. */
export function skillQuery(now: number, skill?: string): MetricQuery {
  return {
    metrics: SKILL_METRICS,
    group_by: skill ? ["skill", "version"] : ["skill"],
    filters: skill ? [{ dimension: "skill", op: "eq", values: [skill] }] : [],
    time: lastDays(now, USAGE_DAYS),
  };
}

/** Usage of each skill, by name. */
export function skillUsage(result: MetricResult | null | undefined): Map<string, SkillUsage> {
  return new Map(
    groups(result, "skill").flatMap((group) =>
      group.key === null ? [] : [[group.key, usageOf(group.values)] as const],
    ),
  );
}

/** Usage of one skill, by version, the newest first. */
export function skillVersions(
  result: MetricResult | null | undefined,
): { version: string; usage: SkillUsage }[] {
  return groupsBy(result, ["skill", "version"])
    .flatMap((row) => {
      const version = row.keys[1];
      return version == null ? [] : [{ version, usage: usageOf(row.values) }];
    })
    .sort((a, b) => Number(b.version) - Number(a.version));
}

export type NodeUsage = { matches: number; evaluations: number };
export type NodeFlag = "never" | "always";

/** Narrows judgements to what a scope covers: its project, or its repository. */
export function guardrailFilters(scope: Scope, scopeId: string | null): Filter[] {
  if (!scopeId || (scope !== "project" && scope !== "repository")) return [];
  return [{ dimension: scope, op: "eq", values: [scopeId] }];
}

/** Every node of every guardrail, what it found, over the window. */
export function guardrailNodesQuery(now: number, filters: Filter[]): MetricQuery {
  return {
    metrics: ["guardrail.node_matches", "guardrail.node_evaluations"],
    group_by: ["guardrail", "node"],
    filters,
    time: lastDays(now, USAGE_DAYS),
    limit: 5000,
  };
}

/** How the judgements of the window ended, by verdict. */
export function verdictsQuery(now: number, filters: Filter[]): MetricQuery {
  return {
    metrics: ["guardrail.evaluations"],
    group_by: ["verdict"],
    filters,
    time: lastDays(now, USAGE_DAYS),
  };
}

/** Usage of the nodes of every guardrail: guardrail name, then node path. */
export function nodeUsage(
  result: MetricResult | null | undefined,
): Map<string, Map<string, NodeUsage>> {
  const byGuardrail = new Map<string, Map<string, NodeUsage>>();
  for (const row of groupsBy(result, ["guardrail", "node"])) {
    const [guardrail, node] = row.keys;
    if (guardrail == null || node == null) continue;
    const nodes = byGuardrail.get(guardrail) ?? new Map<string, NodeUsage>();
    nodes.set(node, {
      matches: row.values["guardrail.node_matches"] ?? 0,
      evaluations: row.values["guardrail.node_evaluations"] ?? 0,
    });
    byGuardrail.set(guardrail, nodes);
  }
  return byGuardrail;
}

/** A node that never held, or always did, once enough judgements say so. */
export function nodeFlag(usage: NodeUsage | undefined): NodeFlag | null {
  if (!usage || usage.evaluations < MIN_JUDGEMENTS) return null;
  if (usage.matches === 0) return "never";
  return usage.matches === usage.evaluations ? "always" : null;
}

/** Judgements by verdict, the most frequent first. */
export function verdictCounts(result: MetricResult | null | undefined) {
  return groups(result, "verdict")
    .flatMap((group) =>
      group.key === null
        ? []
        : [{ verdict: group.key, count: group.values["guardrail.evaluations"] ?? 0 }],
    )
    .sort((a, b) => b.count - a.count);
}
