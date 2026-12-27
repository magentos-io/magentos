/**
 * The quick look at one agent, over whatever screen it was opened from: what
 * it does now, its live output, the messages sent to it, and the two things
 * done to it most (pause it, take its task back).
 */
import { useNavigate } from "@tanstack/react-router";
import { X } from "lucide-react";
import { Dialog as DialogPrimitive } from "radix-ui";
import { useState } from "react";
import { useAttemptMessages, useAttemptOutput } from "@/api/attempts";
import { useRunnerHosts } from "@/api/queries";
import { AgentCharacter } from "@/components/agent/AgentCharacter";
import { PhaseChip, StepBar } from "@/components/agent/parts";
import { type AgentView, useAtelier } from "@/components/atelier/AtelierProvider";
import { AttemptTimeline } from "@/components/atelier/AttemptTimeline";
import { AgentCommandButton } from "@/components/operations/AgentCommandButton";
import { MessageBox } from "@/components/operations/MessageBox";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { Button } from "@/components/ui/button";
import { tokens } from "@/domain/atelier";
import { parseLoopEvent } from "@/domain/loopTimeline";
import type { OutputLine } from "@/gen/OutputLine";
import { AGENT_DRAIN, TASK_MESSAGE, TASK_RELEASE } from "@/gen/ops";
import { AGENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

export const MESSAGE_STATE = {
  queued: "Queued · read at the next round",
  delivered: "Delivered ✓",
  undelivered: "Not delivered: the attempt ended first",
} as const;

export function AgentPanel() {
  const { selected, openAgent, view } = useAtelier();
  const shown = selected ? view(selected) : undefined;
  return (
    <DialogPrimitive.Root
      open={shown !== undefined}
      onOpenChange={(open) => !open && openAgent(null)}
    >
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-[rgba(20,22,27,0.35)]" />
        <DialogPrimitive.Content
          aria-describedby={undefined}
          className="fixed inset-y-0 right-0 z-50 box-border flex w-[min(460px,100%)] flex-col overflow-y-auto bg-panel text-foreground shadow-[-12px_0_40px_rgba(20,22,27,0.18)]"
        >
          {shown && <Panel view={shown} onClose={() => openAgent(null)} />}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

function Panel({ view, onClose }: { view: AgentView; onClose: () => void }) {
  const { offers, can } = useWorkspace();
  const navigate = useNavigate();
  const hosts = useRunnerHosts(can(AGENT_MANAGE));
  const [releasing, setReleasing] = useState(false);
  const { agent, attempt, task, progress } = view;
  const host = hosts.data?.hosts.find((candidate) => candidate.id === agent.host_id)?.name;
  const holds = task?.lease?.holder_id === agent.id && task.lease !== null;

  return (
    <>
      <div
        className="relative flex h-[230px] flex-none items-end justify-center pb-2.5"
        style={{ background: view.soft }}
      >
        <DialogPrimitive.Close
          aria-label="Close"
          className="absolute top-3 right-3 flex size-10 cursor-pointer items-center justify-center rounded-[10px] border-0 bg-white"
        >
          <X className="size-[18px]" aria-hidden />
        </DialogPrimitive.Close>
        <AgentCharacter phase={view.phase} tint={view.tint} size={180} />
      </div>
      <div className="flex flex-col gap-[18px] px-6 pt-5 pb-7">
        <div className="flex flex-col gap-1.5">
          <div className="flex flex-wrap items-center gap-2.5">
            <DialogPrimitive.Title className="m-0 font-display text-[22px] leading-tight font-bold">
              {agent.name}
            </DialogPrimitive.Title>
            <PhaseChip phase={view.phase} label={view.label} tint={view.tint} soft={view.soft} />
          </div>
          <span className="text-[13px] text-muted-foreground">
            Lv. {progress.level} · {progress.rank}
            {host && ` · ${host}`}
            {agent.model && ` · ${agent.model}`}
          </span>
          <span className="text-sm leading-[1.4]">{task?.title ?? "No task"}</span>
        </div>
        <StepBar step={view.step} phase={view.phase} tint={view.tint} named />
        <div className="grid grid-cols-3 gap-2">
          <Stat label="Round" value={attempt ? String(attempt.round + 1) : "—"} />
          <Stat
            label="Tokens"
            value={attempt ? tokens(attempt.input_tokens + attempt.output_tokens) : "—"}
          />
          <Stat label="Integrated" value={String(progress.integrated)} />
        </div>

        {attempt && <AttemptView task={attempt.task_id} epoch={attempt.lease_epoch} />}

        {attempt && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[13px] font-semibold">Messages to the agent</span>
              <button
                type="button"
                onClick={() => {
                  onClose();
                  void navigate({ to: "/chat", search: { task: attempt.task_id } });
                }}
                className="min-h-9 cursor-pointer rounded-full border border-border bg-surface px-3 font-[inherit] text-xs font-semibold text-foreground"
              >
                Open the conversation ↗
              </button>
            </div>
            <SentMessages task={attempt.task_id} epoch={attempt.lease_epoch} />
            {offers(TASK_MESSAGE) && (
              <MessageBox
                task={attempt.task_id}
                epoch={attempt.lease_epoch}
                agentName={agent.name}
                placeholder="e.g. raise the NATS timeout to 5 s"
              />
            )}
          </div>
        )}

        <div className="flex flex-wrap gap-2">
          {offers(AGENT_DRAIN) && !agent.disabled_at && (
            <AgentCommandButton agent={agent.id} name={agent.name} draining={view.draining} large />
          )}
          {holds && task && offers(TASK_RELEASE) && (
            <Button
              variant="danger"
              size="lg"
              className="flex-1"
              onClick={() => setReleasing(true)}
            >
              Release the task
            </Button>
          )}
        </div>
      </div>
      {releasing && task && (
        <ReleaseLeaseDialog
          task={task}
          open
          onOpenChange={(open) => !open && setReleasing(false)}
        />
      )}
    </>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex flex-col gap-0.5 rounded-[10px] bg-background p-2.5">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      <span className="font-display text-lg leading-tight font-bold">{value}</span>
    </div>
  );
}

/** The attempt's output and its loop, from one stream. */
function AttemptView({ task, epoch }: { task: string; epoch: number }) {
  const { output, error } = useAttemptOutput(task);
  const all = output.epoch === epoch ? output.lines : [];
  return (
    <>
      <LiveOutput lines={all.filter((line) => !isLoopLine(line)).slice(-6)} error={error} />
      <AttemptTimeline task={task} epoch={epoch} lines={all} />
    </>
  );
}

const isLoopLine = (line: OutputLine) =>
  line.source === "runner" && parseLoopEvent(line.text) !== null;

/** The attempt's last lines, as its runner prints them. */
function LiveOutput({ lines, error }: { lines: OutputLine[]; error: string | null }) {
  return (
    <div className="flex flex-col gap-2">
      <span className="text-[13px] font-semibold">Live output</span>
      <div
        role="log"
        aria-label="Live output"
        className="flex flex-col rounded-[10px] bg-ink px-3 py-3 font-mono text-xs leading-[1.6] text-ink-foreground"
      >
        {error && <span className="text-[#f7a8c8]">{error}</span>}
        {lines.length === 0 && !error && <span>No output yet.</span>}
        {lines.map((line) => (
          <span key={line.seq} className="break-all whitespace-pre-wrap">
            {line.text}
          </span>
        ))}
        <span aria-hidden className="agent-glow text-[#f7a8c8]">
          ▍
        </span>
      </div>
    </div>
  );
}

function SentMessages({ task, epoch }: { task: string; epoch: number }) {
  const messages = useAttemptMessages(task);
  const sent = (messages.data?.messages ?? []).filter((message) => message.lease_epoch === epoch);
  if (sent.length === 0) {
    return (
      <span className="text-xs text-muted-foreground">
        It reads your message at its next round, without stopping.
      </span>
    );
  }
  return (
    <>
      {sent.map((message) => (
        <div
          key={message.id}
          className="flex max-w-[85%] flex-col gap-1 self-end rounded-xl rounded-br-[4px] bg-ink px-3 py-2.5 text-[13px] leading-[1.4] text-white"
        >
          <span className="break-words">{message.body}</span>
          <span className="text-[11px] text-[#c9ccd4]">{MESSAGE_STATE[message.state]}</span>
        </div>
      ))}
    </>
  );
}
