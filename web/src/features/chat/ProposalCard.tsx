/**
 * A ticket a discussion's agent proposed, in its conversation: you read it,
 * may edit its title and goal, and create it, which makes the work task and
 * closes the discussion. The agent never creates it itself.
 *
 * Creating is up to two calls under keys of one intent: `POST
 * /v1/connections/{id}/issues` when an issue is wanted, then `POST
 * /v1/tasks/{task}/proposals/{id}/accept` linked to it. A retry sends both
 * again under the same keys, so neither is repeated.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { uuid } from "@/api/idempotency";
import { keys, scopes, useRepositoryHead } from "@/api/queries";
import { Input } from "@/components/ui/input";
import { taskLabel } from "@/domain/format";
import { issueConflictHint } from "@/domain/new-task";
import type { AcceptProposalRequest } from "@/gen/AcceptProposalRequest";
import { ISSUE_CREATE, TASK_ACCEPT_TICKET } from "@/gen/ops";
import type { TaskResponse } from "@/gen/TaskResponse";
import type { TicketProposal } from "@/gen/TicketProposal";
import type { TicketSpec } from "@/gen/TicketSpec";
import type { TrackerIssue } from "@/gen/TrackerIssue";

const intentKeys = (intent: string) => ({
  issue: `web-${ISSUE_CREATE.id}-${intent}`,
  accept: `web-${TASK_ACCEPT_TICKET.id}-${intent}`,
});

/** The ticket's spec as Markdown, for the issue it opens. */
function issueBody(spec: TicketSpec, agentName: string): string {
  const lists: [string, string[] | undefined][] = [
    ["Acceptance criteria", spec.acceptance_criteria?.map((item) => `[ ] ${item}`)],
    ["Paths", spec.paths?.map((path) => `\`${path}\``)],
    ["Out of scope", spec.out_of_scope],
    ["Open questions", spec.open_questions],
  ];
  const sections = lists
    .filter(([, items]) => items && items.length > 0)
    .map(([heading, items]) => `## ${heading}\n\n${items?.map((item) => `- ${item}`).join("\n")}`);
  return [
    spec.goal.trim(),
    ...sections,
    `_Proposed by ${agentName} in a Magentos discussion._`,
  ].join("\n\n");
}

export function ProposalCard({
  proposal,
  agentName,
  repositoryId,
  mayCreate,
  tint,
}: {
  proposal: TicketProposal;
  agentName: string;
  repositoryId: string;
  mayCreate: boolean;
  tint: string;
}) {
  const queryClient = useQueryClient();
  const [title, setTitle] = useState(proposal.spec.title);
  const [goal, setGoal] = useState(proposal.spec.goal);
  const [openIssue, setOpenIssue] = useState(false);
  const [onlyThisAgent, setOnlyThisAgent] = useState(false);
  const [intent, setIntent] = useState(uuid);
  const pending = proposal.status === "pending";
  const head = useRepositoryHead(pending && mayCreate ? repositoryId : null);
  const spec: TicketSpec = { ...proposal.spec, title: title.trim(), goal: goal.trim() };
  const edited = spec.title !== proposal.spec.title || spec.goal !== proposal.spec.goal;

  const create = useMutation({
    mutationFn: async (keys: ReturnType<typeof intentKeys>) => {
      const issue =
        openIssue && head.data
          ? await api.post<TrackerIssue>(
              `/v1/connections/${head.data.connection_id}/issues`,
              {
                target: head.data.target,
                title: spec.title,
                description: issueBody(spec, agentName),
              },
              keys.issue,
            )
          : null;
      const request: AcceptProposalRequest = {
        ...(edited ? { spec } : {}),
        ...(onlyThisAgent ? { assigned_agent_id: proposal.agent_id } : {}),
        ...(head.data ? { base_sha: head.data.sha } : {}),
        ...(issue && head.data
          ? {
              external_link: {
                connection_id: head.data.connection_id,
                external_id: issue.external_id,
                ...(issue.url ? { url: issue.url } : {}),
              },
            }
          : {}),
      };
      return api.post<TaskResponse>(
        `/v1/tasks/${proposal.task_id}/proposals/${proposal.id}/accept`,
        request,
        keys.accept,
      );
    },
    onSuccess: (task) => {
      toast.success(`Created ${taskLabel(task.id)}`, { description: task.title });
      void queryClient.invalidateQueries({ queryKey: keys.ticketProposals(proposal.task_id) });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
    },
  });
  const frozen = create.isPending || create.isError;
  const edit = (apply: () => void) => {
    apply();
    setIntent(uuid());
  };
  const problem = !spec.title
    ? "The ticket needs a title."
    : !spec.goal
      ? "The ticket needs a goal."
      : null;
  const failure =
    create.error instanceof ApiError && create.error.status === 409
      ? (issueConflictHint(create.error.message) ?? describeError(create.error))
      : create.error
        ? describeError(create.error)
        : null;

  const list = (heading: string, items: readonly string[] | undefined) =>
    items && items.length > 0 ? (
      <div className="flex flex-col gap-1">
        <span className="text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
          {heading}
        </span>
        <ul className="m-0 flex flex-col gap-0.5 pl-4 text-[13px] leading-[1.45]">
          {items.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
      </div>
    ) : null;

  return (
    <section
      aria-label={`Ticket proposed by ${agentName}`}
      className="flex max-w-[85%] flex-col gap-2.5 self-start rounded-xl border bg-surface px-3.5 py-3"
      style={{ borderColor: tint }}
    >
      <span className="text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
        {pending
          ? `${agentName} proposes a ticket`
          : proposal.status === "accepted"
            ? "Ticket created"
            : "Ticket not created"}
      </span>
      {pending && mayCreate ? (
        <>
          <Input
            aria-label="Ticket title"
            value={title}
            disabled={frozen}
            onChange={(event) => edit(() => setTitle(event.target.value))}
            className="font-semibold"
          />
          <textarea
            aria-label="Ticket goal"
            value={goal}
            disabled={frozen}
            rows={4}
            onChange={(event) => edit(() => setGoal(event.target.value))}
            className="box-border min-w-0 resize-y rounded-[10px] border border-border bg-surface px-3 py-2 font-[inherit] text-[13px] leading-[1.45] text-foreground disabled:opacity-70"
          />
        </>
      ) : (
        <>
          <span className="font-display text-[15px] leading-[1.35] font-semibold">
            {proposal.spec.title}
          </span>
          <p className="m-0 text-[13px] leading-[1.45] whitespace-pre-wrap">{proposal.spec.goal}</p>
        </>
      )}
      {list("Acceptance criteria", proposal.spec.acceptance_criteria)}
      {list("Paths", proposal.spec.paths)}
      {list("Out of scope", proposal.spec.out_of_scope)}
      {list("Open questions", proposal.spec.open_questions)}
      {proposal.status === "accepted" && proposal.created_task_id && (
        <Link
          to="/tasks/$taskId"
          params={{ taskId: proposal.created_task_id }}
          className="text-[13px] font-semibold"
        >
          Open {taskLabel(proposal.created_task_id)}
        </Link>
      )}
      {pending && mayCreate && (
        <form
          className="flex flex-col gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (!problem && !create.isPending) create.mutate(intentKeys(intent));
          }}
        >
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
            {head.data && (
              <label className="flex items-center gap-1.5 text-xs text-soft">
                <input
                  type="checkbox"
                  checked={openIssue}
                  disabled={frozen}
                  onChange={(event) => edit(() => setOpenIssue(event.target.checked))}
                />
                Also open an issue in {head.data.target}
              </label>
            )}
            <label className="flex items-center gap-1.5 text-xs text-soft">
              <input
                type="checkbox"
                checked={onlyThisAgent}
                disabled={frozen}
                onChange={(event) => edit(() => setOnlyThisAgent(event.target.checked))}
              />
              Only {agentName} takes it
            </label>
            <span className="flex-1" />
            {create.isError && (
              <button
                type="button"
                onClick={() => {
                  create.reset();
                  setIntent(uuid());
                }}
                className="min-h-9 cursor-pointer rounded-[10px] border border-border bg-surface px-3 font-[inherit] text-[13px] text-foreground hover:bg-surface-2"
              >
                Discard
              </button>
            )}
            <button
              type="submit"
              disabled={create.isPending || Boolean(problem)}
              className="h-9 cursor-pointer rounded-[10px] border-0 bg-primary px-3.5 font-[inherit] text-[13px] font-semibold text-white disabled:cursor-not-allowed disabled:opacity-60"
            >
              {create.isPending ? "Creating…" : create.isError ? "Try again" : "Create ticket"}
            </button>
          </div>
          {failure ? (
            <p role="alert" className="m-0 text-xs text-destructive">
              {failure}
            </p>
          ) : problem ? (
            <p className="m-0 text-xs text-destructive">{problem}</p>
          ) : (
            <span className="text-[11px] text-muted-foreground">
              Creating it ends this discussion. The task carries only this ticket: whoever takes it
              starts from what is written here.
            </span>
          )}
        </form>
      )}
    </section>
  );
}
