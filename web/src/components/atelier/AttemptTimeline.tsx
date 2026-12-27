/**
 * The loop an attempt runs, as steps with their state, and the controls that
 * pause it, open its gate, or let it go on (`POST /v1/tasks/{id}/control`).
 * Everything is read from the typed lines of the output; the rules stay in
 * the API.
 */
import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { type Timeline, type TimelineStep, loopTimeline } from "@/domain/loopTimeline";
import type { ControlRequest } from "@/gen/ControlRequest";
import type { OutputLine } from "@/gen/OutputLine";
import { TASK_CONTROL } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";

const MARK: Record<TimelineStep["state"], string> = {
  running: "●",
  ok: "✓",
  failed: "✕",
  waiting: "…",
};

export function AttemptTimeline({
  task,
  epoch,
  lines,
}: {
  task: string;
  epoch: number;
  lines: OutputLine[];
}) {
  const { offers } = useWorkspace();
  const timeline = loopTimeline(lines);
  const control = useMutation({
    mutationFn: (request: ControlRequest) =>
      api.post(`/v1/tasks/${task}/control`, request, newIdempotencyKey(TASK_CONTROL.id)),
    onError: (error) => toast.error(error instanceof Error ? error.message : "Not applied"),
  });
  if (timeline.steps.length === 0 && !timeline.waiting && !timeline.selected) return null;
  const may = offers(TASK_CONTROL);
  const send = (command: ControlRequest["command"], extra: object = {}) =>
    control.mutate({ lease_epoch: epoch, command, ...extra } as ControlRequest);
  return (
    <div className="flex flex-col gap-2">
      <span className="text-[13px] font-semibold">Loop</span>
      {timeline.selected && (
        <span className="text-xs text-muted-foreground">
          {timeline.selected.name}
          {timeline.selected.revision > 0 ? ` r${timeline.selected.revision}` : ""}
          {timeline.selected.reasons.length > 0 && ` — ${timeline.selected.reasons.join("; ")}`}
        </span>
      )}
      <ol aria-label="Loop timeline" className="m-0 flex list-none flex-col gap-1 p-0 text-xs">
        {timeline.steps.map((step, index) => (
          <li key={`${step.module}-${step.round}-${index}`} className="flex flex-col">
            <span>
              <span aria-hidden>{MARK[step.state]}</span> {step.module}{" "}
              <span className="text-muted-foreground">round {step.round}</span>
            </span>
            {step.checks.map((check) => (
              <span key={check.name} className="pl-4 text-muted-foreground">
                {check.passed ? "✓" : "✕"} {check.name}
              </span>
            ))}
          </li>
        ))}
        {timeline.edits > 0 && (
          <li className="text-muted-foreground">
            The loop was edited {timeline.edits === 1 ? "once" : `${timeline.edits} times`}.
          </li>
        )}
      </ol>
      {may && <Controls waiting={timeline.waiting} busy={control.isPending} send={send} />}
    </div>
  );
}

function Controls({
  waiting,
  busy,
  send,
}: {
  waiting: Timeline["waiting"];
  busy: boolean;
  send: (command: ControlRequest["command"], extra?: object) => void;
}) {
  const button =
    "min-h-9 cursor-pointer rounded-full border border-border bg-surface px-3 font-[inherit] text-xs font-semibold text-foreground disabled:opacity-50";
  return (
    <div className="flex flex-wrap items-center gap-2">
      {waiting?.reason === "gate" ? (
        <>
          <span className="text-xs text-muted-foreground">
            Waiting for approval before {waiting.module}.
          </span>
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => send("approve", { module: waiting.module })}
          >
            Approve
          </button>
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => send("reject", { module: waiting.module })}
          >
            Reject
          </button>
        </>
      ) : waiting ? (
        <button type="button" className={button} disabled={busy} onClick={() => send("resume")}>
          Resume
        </button>
      ) : (
        <button type="button" className={button} disabled={busy} onClick={() => send("pause")}>
          Pause
        </button>
      )}
    </div>
  );
}
