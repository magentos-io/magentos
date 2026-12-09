/**
 * Disable agent, a `destructive` operation of the catalog (magentos-ops): it
 * asks, names what stops working, and wants the agent's name typed.
 *
 * The intent gets one idempotency key, made when the dialog opens and reused
 * on every retry, so a retry after a lost answer cannot act twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { scopes, useAgentTokens } from "@/api/queries";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { disableAgentCommand } from "@/domain/commands";
import { taskLabel } from "@/domain/format";
import type { AgentResponse } from "@/gen/AgentResponse";
import { AGENT_DISABLE } from "@/gen/ops";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "./OperationDialog";

/** Destructive: disables an agent, and with it every token it holds, once its name is typed. */
export function DisableAgentDialog({
  agent,
  holding,
  open,
  onOpenChange,
}: {
  agent: AgentResponse;
  /** The task the agent holds a lease on, if the console knows of one. */
  holding: { id: string; title: string } | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={open} onOpenChange={onOpenChange} destructive>
      {(done) => <DisableAgent agent={agent} holding={holding} onDone={done} />}
    </OperationDialog>
  );
}

function DisableAgent({
  agent,
  holding,
  onDone,
}: {
  agent: AgentResponse;
  holding: { id: string; title: string } | null;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(AGENT_DISABLE.id));
  // Fetched when the dialog opens, so the list is never a guess.
  const tokens = useAgentTokens(agent.id, true);
  const live = (tokens.data?.tokens ?? []).filter(
    (token) =>
      token.revoked_at === null &&
      (token.expires_at === null || Date.parse(token.expires_at) > Date.now()),
  );

  const disable = useMutation({
    mutationFn: () => api.post(`/v1/agents/${agent.id}/disable`, undefined, key),
    onSuccess: () => {
      toast.success(`${agent.name} disabled`, {
        description: "Its tokens stop working within five minutes.",
      });
      void queryClient.invalidateQueries({ queryKey: scopes.agents });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Disable {agent.name}?</AlertDialogTitle>
      <AlertDialogDescription>
        Every token this agent holds stops working at once, so it can no longer claim, renew, or
        propose anything.
      </AlertDialogDescription>
      <ul className="m-0 flex list-none flex-col gap-1.5 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs">
        <li className="grid grid-cols-[16px_1fr_auto] items-center gap-2">
          <span className="text-destructive" aria-hidden>
            −
          </span>
          <span className="text-foreground">Tokens that stop working</span>
          <span className="font-mono text-muted-foreground">
            {tokens.isPending ? "…" : tokens.isError ? "?" : live.length}
          </span>
        </li>
      </ul>
      {holding && (
        <p className="m-0 text-xs leading-[18px] text-soft">
          It holds the lease on{" "}
          <b className="text-foreground">
            {taskLabel(holding.id)} · {holding.title}
          </b>
          . It can no longer renew it, so the lease lapses on its own; release it to free the task
          sooner.
        </p>
      )}
      <TypedConfirmation expected={agent.name} value={typed} onChange={setTyped} />
      <CommandLine>{disableAgentCommand(agent.id)}</CommandLine>
      <OperationError call={disable} />
      <OperationFooter
        call={disable}
        onConfirm={() => disable.mutate()}
        label="Disable agent"
        retryLabel="Retry disable"
        variant="danger-solid"
        disabled={typed !== agent.name}
      />
    </>
  );
}
