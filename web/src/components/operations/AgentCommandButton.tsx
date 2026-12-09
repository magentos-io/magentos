/**
 * Drain and resume, operations of the catalog (magentos-ops). Resume is
 * `safe` and runs at once; drain asks first.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { AGENT_DRAIN, AGENT_RESUME } from "@/gen/ops";
import { OperationDialog, OperationError, OperationFooter } from "./OperationDialog";

function useCommand(agent: string, command: "drain" | "resume", onDone: () => void) {
  const queryClient = useQueryClient();
  const spec = command === "drain" ? AGENT_DRAIN : AGENT_RESUME;
  // One key per intent: renewed once the intent succeeded.
  const [key, setKey] = useState(() => newIdempotencyKey(spec.id));
  return useMutation({
    mutationFn: () => api.post(`/v1/agents/${agent}/commands`, { command }, key),
    onSuccess: () => {
      setKey(newIdempotencyKey(spec.id));
      void queryClient.invalidateQueries({ queryKey: keys.agentDrains });
      onDone();
    },
  });
}

/** The Atelier's look: a full-width white button that reads Pause or Resume. */
const LARGE =
  "min-h-10 flex-1 cursor-pointer rounded-[10px] border border-border bg-surface px-3 font-[inherit] text-[13px] font-semibold text-foreground hover:bg-surface-2 disabled:opacity-60";

export function AgentCommandButton({
  agent,
  name,
  draining,
  large = false,
  pauseLabel = "Pause",
}: {
  agent: string;
  name: string;
  draining: boolean;
  /** The Atelier's card and panel button, rather than the table's small one. */
  large?: boolean;
  /** What the large button says while the agent claims tasks. */
  pauseLabel?: string;
}) {
  const [asking, setAsking] = useState(false);
  const resume = useCommand(agent, "resume", () => toast.success(`${name} claims tasks again`));
  if (draining) {
    return large ? (
      <button
        type="button"
        className={LARGE}
        disabled={resume.isPending}
        title={resume.error ? describeError(resume.error) : undefined}
        onClick={() => resume.mutate()}
      >
        Resume
      </button>
    ) : (
      <Button
        size="sm"
        disabled={resume.isPending}
        title={resume.error ? describeError(resume.error) : undefined}
        onClick={() => resume.mutate()}
      >
        Resume
      </Button>
    );
  }
  return (
    <>
      {large ? (
        <button type="button" className={LARGE} onClick={() => setAsking(true)}>
          {pauseLabel}
        </button>
      ) : (
        <Button size="sm" onClick={() => setAsking(true)}>
          Drain
        </Button>
      )}
      <OperationDialog open={asking} onOpenChange={setAsking}>
        {(done) => <Drain agent={agent} name={name} onDone={done} />}
      </OperationDialog>
    </>
  );
}

function Drain({ agent, name, onDone }: { agent: string; name: string; onDone: () => void }) {
  const drain = useCommand(agent, "drain", () => {
    toast.success(`${name} pauses after its current task`);
    onDone();
  });
  return (
    <>
      <AlertDialogTitle>Pause {name}?</AlertDialogTitle>
      <AlertDialogDescription>
        Its runner finishes the current task and claims no other until you resume it (a drain).
      </AlertDialogDescription>
      <OperationError call={drain} />
      <OperationFooter
        call={drain}
        onConfirm={() => drain.mutate()}
        label="Pause agent"
        retryLabel="Retry pause"
        variant="warning-solid"
      />
    </>
  );
}
