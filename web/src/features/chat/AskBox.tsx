/**
 * The box of an agent's conversation while it has no task. What you write
 * opens a discussion by default: the agent answers, read-only, and proposes
 * a ticket only when the talk settles something to change. You may instead
 * make it a task at once, with an issue in the repository's tracker when you
 * ask for one. See `domain/ask.ts`.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { uuid } from "@/api/idempotency";
import { scopes, useRepositories, useRepositoryHead } from "@/api/queries";
import { Select } from "@/components/ui/input";
import {
  type AskDraft,
  type AskMode,
  askIssueRequest,
  askProblem,
  askTaskRequest,
  askTitle,
  discusses,
} from "@/domain/ask";
import { taskLabel } from "@/domain/format";
import { issueConflictHint } from "@/domain/new-task";
import { ISSUE_CREATE, TASK_CREATE } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { TaskResponse } from "@/gen/TaskResponse";
import type { TrackerIssue } from "@/gen/TrackerIssue";

/** Keys of one intent: the issue, then the task, so a retry replays both. */
const intentKeys = (intent: string) => ({
  issue: `web-${ISSUE_CREATE.id}-${intent}`,
  task: `web-${TASK_CREATE.id}-${intent}`,
});

export function AskBox({
  agentId,
  agentName,
  projectId,
  asked,
}: {
  agentId: string;
  agentName: string;
  projectId: string;
  /** Tasks assigned to the agent that it has not taken yet. */
  asked: readonly TaskListItem[];
}) {
  const queryClient = useQueryClient();
  const repositories = useRepositories(projectId);
  const list = repositories.data?.repositories ?? [];
  const [repositoryId, setRepositoryId] = useState("");
  const [message, setMessage] = useState("");
  const [openIssue, setOpenIssue] = useState(true);
  const [mode, setMode] = useState<AskMode>("discuss");
  const [intent, setIntent] = useState(uuid);
  // The discussion opened, until the agent joins it and the box gives way.
  const [opened, setOpened] = useState<TaskResponse | null>(null);
  // The project's first repository until another is picked.
  useEffect(() => {
    if (!repositoryId && list[0]) setRepositoryId(list[0].id);
  }, [list, repositoryId]);
  const head = useRepositoryHead(repositoryId || null);

  const draft: AskDraft = {
    mode,
    agentId,
    agentName,
    message,
    repositoryId,
    head: head.data ?? null,
    openIssue,
  };
  const problem = head.isError ? null : askProblem(draft);

  const ask = useMutation({
    mutationFn: async ({
      draft,
      keys,
    }: {
      draft: AskDraft;
      keys: ReturnType<typeof intentKeys>;
    }) => {
      const head = draft.head;
      if (!head) throw new Error("The repository's head is not read yet.");
      const issue =
        draft.openIssue && !discusses(draft)
          ? await api.post<TrackerIssue>(
              `/v1/connections/${head.connection_id}/issues`,
              askIssueRequest(draft, head),
              keys.issue,
            )
          : null;
      return api.post<TaskResponse>("/v1/tasks", askTaskRequest(draft, head, issue), keys.task);
    },
    onSuccess: (task) => {
      if (task.kind === "discussion") {
        setOpened(task);
      } else {
        toast.success(`${agentName} got ${taskLabel(task.id)}`, {
          description: "It takes it as soon as its runner asks for work.",
        });
      }
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      setMessage("");
      setIntent(uuid());
      ask.reset();
    },
  });
  // A failed send keeps its text and keys: sending again replays what landed.
  const frozen = ask.isPending || ask.isError;
  const write = (text: string) => {
    setMessage(text);
    setIntent(uuid());
  };

  const headProblem =
    head.error instanceof ApiError && head.error.code === "UNSUPPORTED_OPERATION"
      ? "This repository has no Git host connection: create its tasks from the Tasks screen."
      : head.error
        ? `Its Git host could not be read: ${describeError(head.error)}`
        : null;
  const failure =
    ask.error instanceof ApiError && ask.error.status === 409
      ? (issueConflictHint(ask.error.message) ?? describeError(ask.error))
      : ask.error
        ? describeError(ask.error)
        : null;

  return (
    <form
      aria-label={`Ask ${agentName}`}
      className="flex flex-col gap-2.5"
      onSubmit={(event) => {
        event.preventDefault();
        if (!problem && !headProblem && !ask.isPending)
          ask.mutate({ draft, keys: intentKeys(intent) });
      }}
    >
      {opened && (
        <p role="status" className="m-0 text-xs text-muted-foreground">
          {agentName} joins the conversation as soon as its runner asks for work…
        </p>
      )}
      {asked.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {asked.map((task) => (
            <li key={task.id} className="text-xs text-muted-foreground">
              Waiting for {agentName} to take{" "}
              <Link to="/tasks/$taskId" params={{ taskId: task.id }}>
                {task.title}
              </Link>
              …
            </li>
          ))}
        </ul>
      )}
      <textarea
        aria-label={`Request to ${agentName}`}
        placeholder={
          mode === "discuss"
            ? `Write to ${agentName}: ask a question or describe a problem.`
            : `Ask ${agentName} for something: the first line becomes the task's title.`
        }
        value={message}
        disabled={frozen}
        rows={3}
        onChange={(event) => write(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.currentTarget.form?.requestSubmit();
          }
        }}
        className="box-border min-w-0 resize-y rounded-xl border border-border bg-surface px-3.5 py-3 font-[inherit] text-sm text-foreground disabled:opacity-70"
      />
      <div className="flex flex-wrap items-center gap-2.5">
        <label className="flex items-center gap-1.5 text-xs text-soft">
          In
          <Select
            aria-label="Repository"
            value={repositoryId}
            disabled={frozen || list.length === 0}
            onChange={(event) => {
              setRepositoryId(event.target.value);
              setIntent(uuid());
            }}
          >
            {list.length === 0 && <option value="">No repository</option>}
            {list.map((repository) => (
              <option key={repository.id} value={repository.id}>
                {repository.name}
              </option>
            ))}
          </Select>
        </label>
        <label className="flex items-center gap-1.5 text-xs text-soft">
          <input
            type="checkbox"
            checked={mode === "task"}
            disabled={frozen}
            onChange={(event) => {
              setMode(event.target.checked ? "task" : "discuss");
              setIntent(uuid());
            }}
          />
          Create the task directly
        </label>
        {mode === "task" && (
          <label className="flex items-center gap-1.5 text-xs text-soft">
            <input
              type="checkbox"
              checked={openIssue}
              disabled={frozen}
              onChange={(event) => {
                setOpenIssue(event.target.checked);
                setIntent(uuid());
              }}
            />
            Also open an issue{head.data ? ` in ${head.data.target}` : ""}
          </label>
        )}
        <span className="flex-1" />
        {ask.isError && (
          <button
            type="button"
            onClick={() => {
              ask.reset();
              setIntent(uuid());
            }}
            className="min-h-11 cursor-pointer rounded-xl border border-border bg-surface px-3.5 font-[inherit] text-sm text-foreground hover:bg-surface-2"
          >
            Discard
          </button>
        )}
        <button
          type="submit"
          disabled={ask.isPending || Boolean(problem) || Boolean(headProblem)}
          className="h-11 cursor-pointer rounded-xl border-0 bg-primary px-[18px] font-[inherit] text-sm font-semibold text-white disabled:cursor-not-allowed disabled:opacity-60"
        >
          {ask.isPending
            ? "Sending…"
            : ask.isError
              ? "Try again"
              : mode === "discuss"
                ? "Send"
                : `Ask ${agentName}`}
        </button>
      </div>
      {failure ? (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      ) : headProblem ? (
        <p className="m-0 text-xs text-destructive">{headProblem}</p>
      ) : (
        <span className="text-[11px] text-muted-foreground">
          {mode === "discuss"
            ? `${agentName} answers here without changing anything. When you describe something to change, it proposes a ticket for you to create.`
            : message.trim()
              ? `Becomes the task “${askTitle(message)}”, for ${agentName} only. It may ask you questions here while it works.`
              : `${agentName} takes what you ask at once, and may ask you questions here while it works.`}
        </span>
      )}
    </form>
  );
}
