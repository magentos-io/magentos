/**
 * Discussions: one conversation per agent, with what it says and what you sent
 * it, its work folded between, a box to tell it something, and its task
 * beside. The same attempt, output and message endpoints as the agent panel,
 * read as a chat. An agent without a task gets a box that asks it for one.
 */
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useAttemptMessages, useAttemptOutput, useTicketProposals } from "@/api/attempts";
import { useRunnerHosts, useTask } from "@/api/queries";
import { AgentCharacter } from "@/components/agent/AgentCharacter";
import { PhaseChip, StepBar } from "@/components/agent/parts";
import { MESSAGE_STATE } from "@/components/atelier/AgentPanel";
import { type AgentView, useAtelier } from "@/components/atelier/AtelierProvider";
import { AgentCommandButton } from "@/components/operations/AgentCommandButton";
import { MessageBox } from "@/components/operations/MessageBox";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { CARD, PAGE } from "@/components/ui/layout";
import { needsYou, tokens } from "@/domain/atelier";
import { clock, taskLabel } from "@/domain/format";
import {
  AGENT_DRAIN,
  TASK_ACCEPT_TICKET,
  TASK_CREATE,
  TASK_MESSAGE,
  TASK_RELEASE,
} from "@/gen/ops";
import { AGENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { AskBox } from "./AskBox";
import { ProposalCard } from "./ProposalCard";
import { buildThread } from "./thread";

const QUICK = [
  "Explain what you are doing",
  "Run the tests again",
  "Summarise where you are, then go on",
];

export function ChatPage() {
  const { views, watching, attempts, streamError } = useAtelier();
  const { task, agent } = useSearch({ from: "/chat" });
  const navigate = useNavigate({ from: "/chat" });

  if (!watching) {
    return (
      <div className={PAGE}>
        <p className="m-0 text-sm text-muted-foreground">This token may not watch attempts.</p>
      </div>
    );
  }

  const current =
    views.find((view) => task !== undefined && view.attempt?.task_id === task) ??
    views.find((view) => agent !== undefined && view.agent.id === agent) ??
    views.find((view) => view.attempt) ??
    views[0];

  const open = (view: AgentView) =>
    void navigate({
      search: view.attempt ? { task: view.attempt.task_id } : { agent: view.agent.id },
    });

  return (
    <div className={PAGE}>
      <div className="flex flex-wrap items-stretch gap-3.5">
        <nav
          aria-label="Conversations"
          className={`${CARD} flex min-w-0 flex-[1_1_220px] flex-col gap-0.5 self-start p-2`}
        >
          {attempts === null && (
            <span className="px-2.5 py-2 text-xs text-muted-foreground">Connecting…</span>
          )}
          {streamError && (
            <span className="px-2.5 py-2 text-xs text-destructive">{streamError}</span>
          )}
          {views.length === 0 && (
            <span className="px-2.5 py-2 text-xs text-muted-foreground">No agent yet.</span>
          )}
          {views.map((view) => {
            const on = view === current;
            return (
              <button
                key={view.agent.id}
                type="button"
                onClick={() => open(view)}
                aria-current={on ? "true" : undefined}
                className="flex min-h-[52px] w-full cursor-pointer items-center gap-2.5 rounded-[10px] border-0 px-2.5 py-1.5 text-left font-[inherit] text-foreground hover:bg-surface-2"
                style={{ background: on ? view.soft : undefined }}
              >
                <AgentCharacter phase={view.phase} tint={view.tint} size={40} />
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate text-[13px] font-semibold">{view.agent.name}</span>
                  <span className="truncate text-xs text-muted-foreground">{view.label}</span>
                </span>
                {needsYou(view.phase) && (
                  <span
                    role="img"
                    aria-label={view.phase === "waiting" ? "waiting for your reply" : "needs you"}
                    className="size-2 flex-none rounded-full bg-primary"
                  />
                )}
              </button>
            );
          })}
        </nav>

        {current ? (
          <Conversation
            key={current.agent.id + (current.attempt?.lease_epoch ?? "")}
            view={current}
          />
        ) : (
          <section className={`${CARD} flex flex-[999_1_420px] items-center justify-center p-10`}>
            <p className="m-0 text-sm text-muted-foreground">
              No agent yet. <Link to="/agents">Enroll one</Link> and its conversation appears here.
            </p>
          </section>
        )}
      </div>
    </div>
  );
}

function Conversation({ view }: { view: AgentView }) {
  const { offers, can } = useWorkspace();
  const { tasks } = useAtelier();
  const hosts = useRunnerHosts(can(AGENT_MANAGE));
  const [releasing, setReleasing] = useState(false);
  const { agent, attempt, task } = view;
  const host = hosts.data?.hosts.find((candidate) => candidate.id === agent.host_id)?.name;
  const holds = task?.lease?.holder_id === agent.id && task.lease !== null;
  const asked = tasks.filter(
    (candidate) => candidate.assigned_agent_id === agent.id && candidate.status === "ready",
  );
  const mayAsk = offers(TASK_CREATE) && !agent.disabled_at;
  // Discussions stay off the task list, so the attempt's task is read alone.
  const detail = useTask(attempt?.task_id ?? "", Boolean(attempt) && !task);
  const discussion = detail.data?.kind === "discussion" ? detail.data : null;
  // A finished attempt's lease is gone: messages to it are refused, so the
  // box below starts a new conversation instead.
  const ended = view.phase === "finished";

  return (
    <>
      <section
        aria-label="Conversation"
        className={`${CARD} flex min-w-0 flex-[999_1_420px] flex-col overflow-hidden`}
      >
        <div
          className="flex items-center gap-3 border-b border-border px-4 py-3"
          style={{ background: view.soft }}
        >
          <AgentCharacter phase={view.phase} tint={view.tint} size={63} />
          <div className="flex min-w-0 flex-1 flex-col items-start gap-1">
            <h2 className="m-0 font-display text-[17px] leading-tight font-semibold">
              {agent.name}
            </h2>
            <PhaseChip phase={view.phase} label={view.label} tint={view.tint} soft={view.soft} />
          </div>
          <span className="text-right text-xs text-muted-foreground">
            {[agent.harness, agent.model].filter(Boolean).join(" · ")}
          </span>
        </div>
        {attempt ? (
          <Thread
            view={view}
            task={attempt.task_id}
            epoch={attempt.lease_epoch}
            discussion={
              discussion
                ? {
                    opening: discussion.description || discussion.title,
                    openedAt: discussion.created_at,
                    repositoryId: discussion.repository.id,
                  }
                : null
            }
          />
        ) : (
          <div className="flex h-[520px] items-center justify-center bg-[#fafafb] px-6 text-center">
            <p className="m-0 max-w-[420px] text-sm text-muted-foreground">
              {agent.name} runs no attempt right now ({view.label.toLowerCase()}).{" "}
              {mayAsk
                ? "Write to it below: it answers without changing anything, and proposes a ticket when you describe something to change."
                : "Its conversation starts when it takes a task."}
            </p>
          </div>
        )}
        <div className="border-t border-border px-4 pt-3 pb-4">
          {attempt && !ended ? (
            offers(TASK_MESSAGE) ? (
              <MessageBox
                task={attempt.task_id}
                epoch={attempt.lease_epoch}
                agentName={agent.name}
                quick={view.phase === "waiting" ? [] : QUICK}
                placeholder={view.phase === "waiting" ? `Answer ${agent.name}…` : undefined}
                large
              />
            ) : (
              <p className="m-0 text-xs text-muted-foreground">
                This token may not write to agents.
              </p>
            )
          ) : mayAsk ? (
            <AskBox
              agentId={agent.id}
              agentName={agent.name}
              projectId={agent.project_id}
              asked={asked}
            />
          ) : (
            <p className="m-0 text-xs text-muted-foreground">
              {agent.disabled_at
                ? `${agent.name} is disabled.`
                : "This token may not create tasks, so it cannot ask an agent for one."}
            </p>
          )}
        </div>
      </section>

      <aside
        aria-label="Task context"
        className="flex min-w-0 flex-[1_1_260px] flex-col gap-3 self-start"
      >
        <div className={`${CARD} flex flex-col gap-2.5 p-4`}>
          <span className="text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
            Task
          </span>
          {discussion ? (
            <>
              <span className="font-display text-[15px] leading-[1.35] font-semibold">
                Discussion
              </span>
              <span className="text-xs leading-[1.4] text-muted-foreground">
                Read-only: nothing changes until you create the ticket {agent.name} proposes.
              </span>
            </>
          ) : task ? (
            <>
              <Link
                to="/tasks/$taskId"
                params={{ taskId: task.id }}
                className="font-display text-[15px] leading-[1.35] font-semibold text-foreground"
              >
                {task.title}
              </Link>
              <span className="font-mono text-xs leading-[1.4] text-muted-foreground">
                {taskLabel(task.id)}
                {host && ` · ${host}`}
              </span>
            </>
          ) : (
            <span className="text-[13px] text-muted-foreground">No task</span>
          )}
          <StepBar step={view.step} phase={view.phase} tint={view.tint} named />
          <div className="grid grid-cols-2 gap-2">
            <Tile label="Round" value={attempt ? String(attempt.round + 1) : "—"} />
            <Tile
              label="Tokens"
              value={attempt ? tokens(attempt.input_tokens + attempt.output_tokens) : "—"}
            />
          </div>
        </div>
        <div className="flex flex-col gap-2">
          {offers(AGENT_DRAIN) && !agent.disabled_at && (
            <div className="flex">
              <AgentCommandButton
                agent={agent.id}
                name={agent.name}
                draining={view.draining}
                large
                pauseLabel="Pause after this task"
              />
            </div>
          )}
          {task && (
            <Link
              to="/tasks/$taskId"
              params={{ taskId: task.id }}
              className="flex min-h-11 items-center justify-center rounded-[10px] border border-border bg-surface text-[13px] font-semibold text-foreground no-underline hover:bg-surface-2 hover:text-foreground"
            >
              Open the task
            </Link>
          )}
          {holds && task && offers(TASK_RELEASE) && (
            <button
              type="button"
              onClick={() => setReleasing(true)}
              className="min-h-11 cursor-pointer rounded-[10px] border border-border bg-surface font-[inherit] text-[13px] font-semibold text-destructive hover:bg-surface-2"
            >
              Release the task
            </button>
          )}
        </div>
      </aside>
      {releasing && task && (
        <ReleaseLeaseDialog
          task={task}
          open
          onOpenChange={(next) => !next && setReleasing(false)}
        />
      )}
    </>
  );
}

function Tile({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-col rounded-[10px] bg-background px-2.5 py-2">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      <span className="font-display text-base leading-[1.3] font-bold">{value}</span>
    </div>
  );
}

type DiscussionContext = {
  /** What the person wrote to open it. */
  opening: string;
  openedAt: string;
  repositoryId: string;
};

function Thread({
  view,
  task,
  epoch,
  discussion,
}: {
  view: AgentView;
  task: string;
  epoch: number;
  discussion: DiscussionContext | null;
}) {
  const { offers } = useWorkspace();
  const { output, error } = useAttemptOutput(task);
  const messages = useAttemptMessages(task);
  const proposals = useTicketProposals(task, discussion !== null);
  // The proposal waiting, or the one accepted: older ones were replaced.
  const shown = (proposals.data?.proposals ?? []).filter(
    (proposal) => proposal.status === "pending" || proposal.status === "accepted",
  );
  const sent = (messages.data?.messages ?? []).filter((message) => message.lease_epoch === epoch);
  const items = buildThread(output.epoch === epoch ? output.lines : [], sent);

  const end = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  // Stays at the latest line while the reader is there.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the thread's length is the trigger
  useEffect(() => {
    if (following.current) end.current?.scrollIntoView?.({ block: "end" });
  }, [items.length, output.lines.length, shown.length]);

  return (
    <div
      role="log"
      aria-label={`Conversation with ${view.agent.name}`}
      onScroll={(event) => {
        const box = event.currentTarget;
        following.current = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
      }}
      className="flex h-[520px] flex-col gap-3 overflow-y-auto bg-[#fafafb] px-4 py-[18px]"
    >
      {discussion ? (
        <>
          <Pill>Discussion with {view.agent.name}: it reads, it changes nothing</Pill>
          <div className="flex max-w-[78%] flex-col items-end gap-1 self-end">
            <p className="m-0 rounded-xl rounded-br-[4px] bg-ink px-3 py-2.5 text-sm leading-[1.45] break-words whitespace-pre-wrap text-white">
              {discussion.opening}
            </p>
            <span className="text-[11px] text-muted-foreground">
              You · {clock(discussion.openedAt)}
            </span>
          </div>
        </>
      ) : (
        <Pill>
          {view.agent.name} took “{view.task?.title ?? taskLabel(task)}”
        </Pill>
      )}
      {error && <Pill>{error}</Pill>}
      {items.length === 0 && (
        <Pill>
          {discussion
            ? `${view.agent.name} is reading…`
            : "No output yet. You can still write to it."}
        </Pill>
      )}
      {items.map((item) => {
        switch (item.kind) {
          case "message":
            return (
              <div key={item.key} className="flex max-w-[78%] flex-col items-end gap-1 self-end">
                <p className="m-0 rounded-xl rounded-br-[4px] bg-ink px-3 py-2.5 text-sm leading-[1.45] break-words whitespace-pre-wrap text-white">
                  {item.message.body}
                </p>
                <span className="text-[11px] text-muted-foreground">
                  You · {clock(item.at)} · {MESSAGE_STATE[item.message.state]}
                </span>
              </div>
            );
          case "say":
            return (
              <div
                key={item.key}
                className="flex max-w-[78%] flex-col items-start gap-1 self-start"
              >
                <p
                  className="m-0 rounded-xl rounded-bl-[4px] border border-border bg-surface px-3 py-2.5 text-sm leading-[1.45] break-words whitespace-pre-wrap text-foreground"
                  style={item.asks ? { borderColor: view.tint } : undefined}
                >
                  {item.text}
                </p>
                <span className="text-[11px] text-muted-foreground">
                  {view.agent.name} · {clock(item.at)}
                  {item.asks && " · asks you"}
                </span>
              </div>
            );
          case "work":
            return (
              <details
                key={item.key}
                className="max-w-[85%] self-start text-xs text-muted-foreground"
              >
                <summary className="cursor-pointer select-none">
                  {item.steps.length === 1 ? "1 step" : `${item.steps.length} steps`} ·{" "}
                  {item.steps.at(-1)}
                </summary>
                <pre className="m-0 mt-1.5 overflow-x-auto rounded-[10px] bg-ink px-3 py-2.5 font-mono text-xs leading-[1.6] break-all whitespace-pre-wrap text-ink-foreground">
                  {item.steps.join("\n")}
                </pre>
              </details>
            );
          default:
            return null;
        }
      })}
      {discussion &&
        shown.map((proposal) => (
          <ProposalCard
            key={proposal.id}
            proposal={proposal}
            agentName={view.agent.name}
            repositoryId={discussion.repositoryId}
            mayCreate={offers(TASK_ACCEPT_TICKET)}
            tint={view.tint}
          />
        ))}
      {view.phase === "waiting" && (
        <div
          className="flex items-center gap-2 self-center rounded-full px-3 py-1.5 text-xs font-semibold"
          style={{ background: view.soft, color: "#9c1a52" }}
        >
          {view.agent.name} is waiting for your reply
        </div>
      )}
      {view.phase === "stuck" && (
        <div className="flex items-center gap-2 self-center rounded-full bg-[#fdecec] px-3 py-1.5 text-xs font-semibold text-[#b4232a]">
          <span
            aria-hidden
            className="flex size-4 items-center justify-center rounded-full bg-[#d93036] text-[11px] font-extrabold text-white"
          >
            !
          </span>
          {view.agent.name} stopped renewing its lease: it may need a word
        </div>
      )}
      <div ref={end} />
    </div>
  );
}

function Pill({ children }: { children: ReactNode }) {
  return (
    <div className="self-center rounded-full bg-row px-2.5 py-1 text-center text-xs text-muted-foreground">
      {children}
    </div>
  );
}
