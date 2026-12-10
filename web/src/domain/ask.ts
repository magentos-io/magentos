/**
 * Writing to an agent from its conversation, without I/O. By default the
 * message opens a discussion: a read-only task of kind `discussion`, assigned
 * to that agent, kept off boards, in which it answers and proposes a ticket
 * only when the talk settles something to change. Asked to, the message
 * becomes a work task at once instead, with an issue in the repository's
 * tracker first if wanted.
 *
 * Sending is up to two calls under keys of one intent: `POST
 * /v1/connections/{id}/issues` (work only), then `POST /v1/tasks` linked to
 * that issue. A retry sends both again under the same keys, so neither is
 * repeated.
 */
import type { CreateTaskRequest } from "@/gen/CreateTaskRequest";
import type { CreateTrackerIssueRequest } from "@/gen/CreateTrackerIssueRequest";
import type { RepositoryHeadResponse } from "@/gen/RepositoryHeadResponse";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import { LONGEST_DESCRIPTION } from "./new-task";

/** Longest title taken from the request's first line, in characters. */
export const LONGEST_TITLE = 120;

/** Whether a message opens a discussion or becomes a work task at once. */
export type AskMode = "discuss" | "task";

/** What the box holds before it sends anything. */
export type AskDraft = {
  /** `discuss` when absent. */
  mode?: AskMode;
  agentId: string;
  agentName: string;
  message: string;
  repositoryId: string;
  /** The repository's tracker and the commit the task starts from, once read. */
  head: RepositoryHeadResponse | null;
  openIssue: boolean;
};

/** The task's title: the request's first line, cut at a word when too long. */
export function askTitle(message: string): string {
  const first =
    message
      .split("\n")
      .map((line) => line.trim())
      .find(Boolean) ?? "";
  const chars = [...first];
  if (chars.length <= LONGEST_TITLE) return first;
  const cut = chars.slice(0, LONGEST_TITLE - 1).join("");
  const space = cut.lastIndexOf(" ");
  return `${space > LONGEST_TITLE / 2 ? cut.slice(0, space) : cut}…`;
}

/** Whether the draft opens a discussion. */
export const discusses = (draft: AskDraft) => (draft.mode ?? "discuss") === "discuss";

/** Why the draft cannot be sent yet, or null when it can. */
export function askProblem(draft: AskDraft): string | null {
  if (!draft.message.trim())
    return discusses(draft)
      ? `Say something to ${draft.agentName}.`
      : `Tell ${draft.agentName} what to do.`;
  if ([...draft.message].length > LONGEST_DESCRIPTION)
    return `A request holds at most ${LONGEST_DESCRIPTION.toLocaleString()} characters.`;
  if (!draft.repositoryId) return "Pick the repository it works in.";
  if (!draft.head) return "Reading the repository's head…";
  return null;
}

/** The issue opened for the request, in the repository's tracker. */
export function askIssueRequest(draft: AskDraft, head: RepositoryHeadResponse) {
  return {
    target: head.target,
    title: askTitle(draft.message),
    description: `${draft.message.trim()}\n\n_Asked of ${draft.agentName} from Magentos._`,
  } satisfies CreateTrackerIssueRequest;
}

/** The body of `POST /v1/tasks`: the request, assigned to the agent, linked to `issue` if one was opened. */
export function askTaskRequest(
  draft: AskDraft,
  head: RepositoryHeadResponse,
  issue: TrackerIssue | null,
): CreateTaskRequest {
  if (discusses(draft)) {
    return {
      repository_id: draft.repositoryId,
      title: askTitle(draft.message),
      description: draft.message.trim(),
      base_sha: head.sha,
      assigned_agent_id: draft.agentId,
      kind: "discussion",
    };
  }
  return {
    repository_id: draft.repositoryId,
    title: askTitle(draft.message),
    description: draft.message.trim(),
    base_sha: head.sha,
    assigned_agent_id: draft.agentId,
    ...(issue
      ? {
          external_link: {
            connection_id: head.connection_id,
            external_id: issue.external_id,
            ...(issue.url ? { url: issue.url } : {}),
          },
        }
      : {}),
  };
}
