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

export function AgentCommandButton({
  agent,
  name,
  draining,
}: {
  agent: string;
  name: string;
  draining: boolean;
}) {
  const [asking, setAsking] = useState(false);
  const resume = useCommand(agent, "resume", () => toast.success(`${name} claims tasks again`));
  if (draining) {
    return (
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
      <Button size="sm" onClick={() => setAsking(true)}>
        Drain
      </Button>
      <OperationDialog open={asking} onOpenChange={setAsking}>
        {(done) => <Drain agent={agent} name={name} onDone={done} />}
      </OperationDialog>
    </>
  );
}

function Drain({ agent, name, onDone }: { agent: string; name: string; onDone: () => void }) {
  const drain = useCommand(agent, "drain", () => {
    toast.success(`${name} is draining`);
    onDone();
  });
  return (
    <>
      <AlertDialogTitle>Drain {name}?</AlertDialogTitle>
      <AlertDialogDescription>
        Its runner finishes the current task and claims no other until you resume it.
      </AlertDialogDescription>
      <OperationError call={drain} />
      <OperationFooter
        call={drain}
        onConfirm={() => drain.mutate()}
        label="Drain agent"
        retryLabel="Retry drain"
        variant="warning-solid"
      />
    </>
  );
}
