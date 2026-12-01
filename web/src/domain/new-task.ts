/**
 * The New task panel's rules, without I/O: what a task created from an issue
 * or described by hand sends, what stops it, and the commands that make the
 * same requests.
 *
 * Creating is one `POST /v1/tasks`, then one `PUT` per requirement tag and
 * one for the dependency: the API has no route that does all three at once.
 */
import type { CreateTaskRequest } from "@/gen/CreateTaskRequest";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import { isCommitSha } from "./code";

/** Where the task's text comes from. */
export type TaskSource = "issue" | "blank";

/** Bounds the API holds a priority to. */
export const LOWEST_PRIORITY = -100;
export const HIGHEST_PRIORITY = 100;
/** Longest description the API accepts, in characters: a GitHub issue body. */
export const LONGEST_DESCRIPTION = 65_536;
/** Prefix of a task tag that only agents carrying the same tag satisfy. */
export const REQUIRES = "requires.";

/** A `requires.*` task tag: `value` empty accepts any value. */
export type Requirement = { key: string; value: string };

/**
 * Reads `requires.lang=ts`, `lang=ts`, or `requires.gpu`. The prefix is added
 * when missing, since only `requires.*` tags steer `task_next`. Returns the
 * reason when the text names no requirement.
 */
export function parseRequirement(text: string): Requirement | string {
  const [rawKey = "", ...rest] = text.trim().split("=");
  const bare = rawKey.trim();
  const key = bare.startsWith(REQUIRES) ? bare : `${REQUIRES}${bare}`;
  if (key === REQUIRES) return "Name what the agent must carry, such as lang=ts.";
  if (/\s/.test(key)) return "A tag key holds no spaces.";
  return { key, value: rest.join("=").trim() };
}

export const requirementLabel = (requirement: Requirement) =>
  requirement.value ? `${requirement.key}=${requirement.value}` : requirement.key;

/** Adds `requirement`, replacing one with the same key: a task holds one tag per key. */
export const withRequirement = (list: readonly Requirement[], requirement: Requirement) => [
  ...list.filter((existing) => existing.key !== requirement.key),
  requirement,
];

/** What the panel holds before it sends anything. */
export type NewTaskDraft = {
  repositoryId: string;
  title: string;
  description: string;
  priority: string;
  baseSha: string;
  /** The issue the task mirrors, with the connection that reads it. */
  issue: { connectionId: string; issue: TrackerIssue } | null;
  requirements: readonly Requirement[];
  dependsOn: string | null;
};

/** The title and instructions a task starts with when it mirrors `issue`. */
export const draftFromIssue = (issue: TrackerIssue) => ({
  title: issue.title,
  description: [...issue.description].slice(0, LONGEST_DESCRIPTION).join(""),
});

/** Why the draft cannot be sent yet, or null when it can. */
export function newTaskProblem(draft: NewTaskDraft): string | null {
  const priority = Number(draft.priority);
  if (!draft.repositoryId) return "Pick the repository the task works in.";
  if (draft.title.trim() === "") return "A task needs a title.";
  if (!isCommitSha(draft.baseSha.trim())) return "The base is a full commit SHA (40 or 64 hex).";
  if (!Number.isInteger(priority) || priority < LOWEST_PRIORITY || priority > HIGHEST_PRIORITY)
    return `The priority goes from ${LOWEST_PRIORITY} to ${HIGHEST_PRIORITY}.`;
  if ([...draft.description].length > LONGEST_DESCRIPTION)
    return `The instructions hold at most ${LONGEST_DESCRIPTION.toLocaleString()} characters.`;
  return null;
}

/** The body of `POST /v1/tasks`: absent fields are left out, as the CLI does. */
export function createTaskRequest(draft: NewTaskDraft): CreateTaskRequest {
  const priority = Number(draft.priority);
  const link = draft.issue;
  return {
    repository_id: draft.repositoryId,
    title: draft.title.trim(),
    base_sha: draft.baseSha.trim().toLowerCase(),
    ...(draft.description.trim() ? { description: draft.description } : {}),
    ...(priority !== 0 ? { priority } : {}),
    ...(link
      ? {
          external_link: {
            connection_id: link.connectionId,
            external_id: link.issue.external_id,
            ...(link.issue.url ? { url: link.issue.url } : {}),
          },
        }
      : {}),
  };
}

/** Quotes `text` for a POSIX shell when it needs it, as the catalog does. */
const quoted = (text: string) =>
  /^[A-Za-z0-9_./:@=#-]+$/.test(text) ? text : `'${text.replaceAll("'", String.raw`'\''`)}'`;

/** The `magentos` commands that make the same requests, one per line. */
export function newTaskCommands(draft: NewTaskDraft): string[] {
  const request = createTaskRequest(draft);
  const link = request.external_link;
  const create = [
    `task_id=$(magentos tasks create --repository-id ${request.repository_id}`,
    `--title ${quoted(request.title)} --base-sha ${request.base_sha}`,
    request.description != null && "--description-file description.md",
    request.priority != null && `--priority ${request.priority}`,
    link &&
      `--external-connection-id ${link.connection_id} --external-id ${quoted(link.external_id)}`,
    link?.url && `--external-url ${quoted(link.url)}`,
    "| jq -r .id)",
  ]
    .filter(Boolean)
    .join(" ");
  return [
    create,
    ...draft.requirements.map(
      (requirement) => `magentos tags set task "$task_id" ${quoted(requirementLabel(requirement))}`,
    ),
    ...(draft.dependsOn
      ? [`magentos tasks depend --task-id "$task_id" --on ${draft.dependsOn}`]
      : []),
  ];
}

/** Tasks a new one may wait on: those of the same repository's project that
 * have not finished, newest first. */
export const dependencyCandidates = (tasks: readonly TaskListItem[]) =>
  tasks.filter((task) => !["completed", "cancelled", "failed"].includes(task.status)).reverse();

/** What the API's answer to a create with a tracker link means for the panel. */
export function issueConflictHint(message: string): string | null {
  return /already linked/i.test(message)
    ? "This issue already mirrors a task: one issue feeds one task."
    : null;
}

/** Whether an agent carrying `tags` meets every requirement, as `task_next`
 * decides: the same key, and the same value when the requirement has one. */
export const meetsRequirements = (
  requirements: readonly Requirement[],
  tags: readonly { key: string; value: string }[],
) =>
  requirements.every((requirement) =>
    tags.some(
      (tag) =>
        tag.key === requirement.key && (!requirement.value || tag.value === requirement.value),
    ),
  );

/** One line on who will take the task, from the enabled agents and their tags. */
export function takersHint(
  requirements: readonly Requirement[],
  agents: readonly { name: string; tags: readonly { key: string; value: string }[] | undefined }[],
): string {
  if (agents.length === 0) return "No agent is enrolled in this project yet.";
  if (requirements.length === 0) return "Any agent of the project may take it.";
  if (agents.some((agent) => agent.tags === undefined)) return "Reading the agents' tags…";
  const takers = agents.filter((agent) => meetsRequirements(requirements, agent.tags ?? []));
  if (takers.length === 0) return "No agent carries these tags yet: the task waits until one does.";
  const names = takers.map((agent) => agent.name);
  const listed =
    names.length > 3
      ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more`
      : names.join(", ");
  return `${takers.length === agents.length ? "Every agent matches" : `Only ${listed} ${takers.length === 1 ? "matches" : "match"}`}. The next one to ask for work gets it.`;
}
