/**
 * The inventory's figures from analytics. Analytics is optional and a figure
 * is never worth a failure on the inventory, so every hook answers `null`
 * while loading, when the service is not deployed, and when it refuses.
 */
import { useMemo } from "react";
import { useMetrics } from "@/api/analytics";
import {
  guardrailNodesQuery,
  nodeUsage,
  skillQuery,
  skillUsage,
  skillVersions,
  verdictCounts,
  verdictsQuery,
} from "@/domain/usage";
import type { Filter } from "@/gen/Filter";

/** What each skill was handed to, by name; `null` without figures. */
export function useSkillUsage(enabled = true) {
  const answer = useMetrics(skillQuery(Date.now()), enabled);
  return useMemo(() => (answer.data ? skillUsage(answer.data) : null), [answer.data]);
}

/** One skill's figures, by version. */
export function useSkillVersions(skill: string) {
  const answer = useMetrics(skillQuery(Date.now(), skill));
  return useMemo(() => (answer.data ? skillVersions(answer.data) : null), [answer.data]);
}

/** What the nodes of every guardrail found, and how the judgements ended. */
export function useGuardrailUsage(filters: Filter[], enabled = true) {
  const now = Date.now();
  const nodes = useMetrics(guardrailNodesQuery(now, filters), enabled);
  const verdicts = useMetrics(verdictsQuery(now, filters), enabled);
  return useMemo(
    () =>
      nodes.data ? { nodes: nodeUsage(nodes.data), verdicts: verdictCounts(verdicts.data) } : null,
    [nodes.data, verdicts.data],
  );
}
