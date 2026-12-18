/**
 * The skills of the inventory: the instructions agents receive when they work
 * (docs/SKILLS.md). A skill is a draft, written here or imported from a
 * repository, until an operator reads it and approves exactly that text; the
 * scan beside it says what to look at, and blocks what holds a secret. Agents
 * receive approved skills only, from what each is assigned to.
 */
import { useQueryClient } from "@tanstack/react-query";
import { Sparkles } from "lucide-react";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useSkillAssignments, useSkillScan, useSkills } from "@/api/queries";
import { useSkillUsage, useSkillVersions } from "@/api/usage";
import { duration } from "@/domain/format";
import { reachOf } from "@/domain/skills";
import { type SkillUsage, USAGE_DAYS } from "@/domain/usage";
import type { AssignmentSource } from "@/features/inventory/kit/AssignmentTree";
import type { InventoryModule, InventoryView } from "@/features/inventory/kit/module";
import {
  type ReviewedTextAdapter,
  ReviewedTextsWorkspace,
} from "@/features/inventory/kit/ReviewedTexts";
import type { SkillResponse } from "@/gen/SkillResponse";
import type { SkillScope } from "@/gen/SkillScope";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { SkillCreate } from "./SkillCreate";

/** What may be done with skills at all, or why not. */
function useSkillsAccess() {
  const { can, organization } = useWorkspace();
  if (!can(CATALOG_MANAGE)) return { blocked: "Skills are managed by an administrator." } as const;
  if (!organization) {
    return { blocked: "Skills belong to an organization. Pick one first." } as const;
  }
  return { blocked: null, organization: organization.id } as const;
}

/** What analytics says of a skill in one line, or nothing without analytics. */
export function usageLine(usage: SkillUsage | undefined): string {
  if (!usage || usage.deliveries === 0) return `Not delivered in ${USAGE_DAYS} days`;
  const share =
    usage.integratedShare === null
      ? ""
      : ` · ${Math.round(usage.integratedShare * 100)}% of attempts integrated`;
  return `Delivered ${Math.round(usage.deliveries)}× in ${USAGE_DAYS} days${share}`;
}

/** A skill's assignments, for the tree: projects, repositories, and agents, never the organization. */
function useAssignments(skill: SkillResponse): AssignmentSource {
  const client = useQueryClient();
  const assignments = useSkillAssignments(skill.id);
  const [failure, setFailure] = useState<string | null>(null);
  const held = assignments.data?.assignments ?? [];
  return {
    held,
    failure,
    reach: (scope, id, project) =>
      scope === "organization" ? "none" : reachOf(held, { scope, id, project: project ?? id }),
    change: async (scope, id, assign) => {
      setFailure(null);
      try {
        await (assign
          ? api.post(
              `/v1/skills/${skill.id}/assignments`,
              { scope, scope_id: id },
              newIdempotencyKey("io.magentos.skill.assign"),
            )
          : api.delete(
              `/v1/skills/${skill.id}/assignments/${scope as SkillScope}/${id}`,
              newIdempotencyKey("io.magentos.skill.unassign"),
            ));
      } catch (error) {
        setFailure(describeError(error));
      } finally {
        await client.invalidateQueries({ queryKey: keys.skillAssignments(skill.id) });
      }
    },
  };
}

/** How often analytics saw the skill delivered, by version, and how those attempts ended. */
function UsagePanel({ skill }: { skill: SkillResponse }) {
  const versions = useSkillVersions(skill.name);
  // Without analytics there is nothing to say, and nothing is invented.
  if (versions === null) {
    return <p className="m-0 text-xs text-muted-foreground">Analytics is not available.</p>;
  }
  return (
    <section aria-label="Usage" className="flex flex-col gap-3">
      <p className="m-0 max-w-[720px] text-xs text-muted-foreground">
        Over the last {USAGE_DAYS} days. Delivered to an agent, not read: the harness does not say.
        Skills go to the tasks they are assigned to, so this is a correlation, not a cause.
      </p>
      {versions.length === 0 ? (
        <p className="m-0 text-xs text-muted-foreground">Not delivered in this period.</p>
      ) : (
        <table className="w-full border-collapse text-xs">
          <thead>
            <tr className="text-left text-muted-foreground">
              <th className="py-1.5 font-medium">Version</th>
              <th className="py-1.5 font-medium">Deliveries</th>
              <th className="py-1.5 font-medium">Integrated</th>
              <th className="py-1.5 font-medium">Typical attempt</th>
            </tr>
          </thead>
          <tbody>
            {versions.map(({ version, usage }) => (
              <tr key={version} className="border-t border-border">
                <td className="py-1.5">v{version}</td>
                <td className="py-1.5 tabular-nums">{Math.round(usage.deliveries)}</td>
                <td className="py-1.5 tabular-nums">
                  {usage.integratedShare === null
                    ? "—"
                    : `${Math.round(usage.integratedShare * 100)}%`}
                </td>
                <td className="py-1.5 tabular-nums">
                  {usage.medianSeconds === null ? "—" : duration(usage.medianSeconds)}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

/** One line under each approved card, from analytics when it answers. */
function UsageFooter({ skill }: { skill: SkillResponse }) {
  const usage = useSkillUsage(true);
  if (!usage || skill.status !== "approved") return null;
  return <span>{usageLine(usage.get(skill.name))}</span>;
}

const adapter: ReviewedTextAdapter<SkillResponse> = {
  noun: "skill",
  plural: "skills",
  useAccess: useSkillsAccess,
  useItems: (organization) => {
    const skills = useSkills(organization);
    return { items: skills.data?.skills, isError: skills.isError };
  },
  useScan: (id) => {
    const scan = useSkillScan(id);
    return { findings: scan.data?.findings ?? [], pending: scan.isPending };
  },
  useAssignments,
  title: (skill) => skill.name,
  origin: (skill) =>
    skill.source
      ? `from ${skill.source.repository} at ${skill.source.commit_sha.slice(0, 7)}`
      : "written here",
  cardFooter: (skill) => <UsageFooter skill={skill} />,
  editsDescription: false,
  approvedNote: "agents receive this text wherever it is assigned.",
  deleteConsequence: "Agents stop receiving it, and its assignments go with it.",
  Create: ({ organization, onCreated }) => (
    <SkillCreate organization={organization} onCreated={onCreated} />
  ),
  extraPanels: (skill) =>
    skill.status === "approved"
      ? [{ id: "usage", label: "Usage", content: <UsagePanel skill={skill} /> }]
      : [],
  save: (skill, { body }) =>
    api.put(`/v1/skills/${skill.id}`, { body }, newIdempotencyKey("io.magentos.skill.update")),
  approve: (skill) =>
    api.post(
      `/v1/skills/${skill.id}/approve`,
      { content_hash: skill.content_hash },
      newIdempotencyKey("io.magentos.skill.approve"),
    ),
  remove: (skill) =>
    api.delete(`/v1/skills/${skill.id}`, newIdempotencyKey("io.magentos.skill.delete")),
  refresh: async (client, organization, skill) => {
    await Promise.all([
      client.invalidateQueries({ queryKey: keys.skills(organization) }),
      client.invalidateQueries({ queryKey: keys.skillScan(skill.id) }),
    ]);
  },
};

export const skillsModule: InventoryModule = {
  kind: "skills",
  label: "Skills",
  icon: Sparkles,
  blurb:
    "Instructions agents receive when they work. A skill is a draft until you approve the text you read, then reaches the places you assign it to.",
  Workspace: (view: InventoryView) => <ReviewedTextsWorkspace adapter={adapter} view={view} />,
};
