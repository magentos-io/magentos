/**
 * The organization the console shows, and what its home page sums up across
 * the organization's projects.
 */
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { needsYou } from "./attention";
import { leaseIsLive } from "./status";

/** Whether `organization` directly owns `project`. */
export function ownedBy(project: ProjectResponse, organization: string): boolean {
  return project.owner?.owner_type === "organization" && project.owner.owner_id === organization;
}

export type OrganizationScope = {
  /** The organization shown, or null for every project the caller reads. */
  organizationId: string | null;
  /** The projects the console offers in that scope. */
  projects: ProjectResponse[];
};

/**
 * Which organization the console shows. `stored` is the browser's last
 * choice, `"all"` when it was every project; without one, the organization
 * owning `storedProject`, else the first organization that owns a project,
 * else (no project at all) the first organization. Without organizations,
 * every project.
 */
export function organizationScope(
  organizations: readonly OrganizationResponse[],
  projects: readonly ProjectResponse[],
  stored: string | null,
  storedProject: string | null,
): OrganizationScope {
  const all = { organizationId: null, projects: [...projects] };
  if (organizations.length === 0 || stored === ALL_PROJECTS) return all;
  const known = (id: string | null | undefined) =>
    id && organizations.some((organization) => organization.id === id) ? id : null;
  const remembered = projects.find((project) => project.id === storedProject);
  const chosen =
    known(stored) ??
    known(remembered?.owner?.owner_type === "organization" ? remembered.owner.owner_id : null) ??
    organizations.find((organization) =>
      projects.some((project) => ownedBy(project, organization.id)),
    )?.id ??
    // No project yet (a fresh organization): show the first organization, so
    // the console can still create its first project.
    (projects.length === 0 ? organizations[0]?.id : null) ??
    null;
  if (chosen === null) return all;
  return {
    organizationId: chosen,
    projects: projects.filter((project) => ownedBy(project, chosen)),
  };
}

/** What `stored` holds when the operator chose every project. */
export const ALL_PROJECTS = "all";

/** Two letters for an organization's badge: `AE` for Acme Engineering. */
export function initials(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/)
    .filter(Boolean);
  const letters =
    words.length >= 2 ? `${words[0]?.[0] ?? ""}${words[1]?.[0] ?? ""}` : name.trim().slice(0, 2);
  return letters.toUpperCase() || "?";
}

/** One project's line in the organization's project table. */
export type ProjectSummary = {
  project: ProjectResponse;
  repositories: number | null;
  /** Tasks not done yet; null while unknown. */
  openTasks: number | null;
  /** Leases held now, by agents still renewing. */
  working: number | null;
  agents: number | null;
};

export function summarizeProject(
  project: ProjectResponse,
  data: {
    tasks?: readonly TaskListItem[];
    repositories?: number;
    agents?: number;
  },
  now: number,
): ProjectSummary {
  const tasks = data.tasks;
  return {
    project,
    repositories: data.repositories ?? null,
    openTasks: tasks ? tasks.filter((task) => task.status !== "done").length : null,
    working: tasks
      ? tasks.filter((task) => task.lease && leaseIsLive(task.status, task.lease, now)).length
      : null,
    agents: data.agents ?? null,
  };
}

/** The kinds of the "Needs you" cards, most urgent first. */
export const NEED_CARDS = [
  { kind: "lease", label: "Stuck or silent lease", text: "an agent stopped renewing" },
  { kind: "approve", label: "Awaiting approval", text: "changes passed their checks" },
  { kind: "failed", label: "Failed or blocked", text: "tasks to requeue" },
  { kind: "review", label: "In review", text: "changes proposed or validating" },
] as const;
export type NeedCard = (typeof NEED_CARDS)[number]["kind"];

/** How many things of each card's kind wait across `projects`, and the first
 * project where each does, so a card can open it. */
export function organizationNeeds(
  projects: readonly { projectId: string; tasks: TaskListItem[]; changes: ChangeResponse[] }[],
  now: number,
  waiting?: ReadonlySet<string>,
): Record<NeedCard, { count: number; projectId: string | null }> {
  const result: Record<NeedCard, { count: number; projectId: string | null }> = {
    lease: { count: 0, projectId: null },
    approve: { count: 0, projectId: null },
    failed: { count: 0, projectId: null },
    review: { count: 0, projectId: null },
  };
  for (const { projectId, tasks, changes } of projects) {
    for (const need of needsYou(tasks, changes, now, waiting)) {
      const card: NeedCard =
        need.kind === "stuck" || need.kind === "silent"
          ? "lease"
          : need.kind === "blocked"
            ? "failed"
            : need.kind;
      result[card].count += 1;
      result[card].projectId ??= projectId;
    }
  }
  return result;
}

/** What finishes a step of the organization's setup list, each done in a
 * side panel of the organization's home. */
export type SetupAction = "connection" | "project" | "repository" | "agent" | "secret";

/** One step of the organization's setup list; `action` is null when nothing
 * is left to do from the console. */
export type SetupStep = { label: string; done: boolean; action: SetupAction | null };

export function setupSteps(facts: {
  connections: number;
  projects: number;
  repositories: number;
  agents: number;
  secrets: number | null;
}): SetupStep[] {
  return [
    { label: "Create the organization", done: true, action: null },
    { label: "Connect a Git host", done: facts.connections > 0, action: "connection" },
    { label: "Create a project", done: facts.projects > 0, action: "project" },
    { label: "Register a repository", done: facts.repositories > 0, action: "repository" },
    { label: "Enroll an agent", done: facts.agents > 0, action: "agent" },
    ...(facts.secrets === null
      ? []
      : [{ label: "Add secrets for checks", done: facts.secrets > 0, action: "secret" as const }]),
  ];
}
