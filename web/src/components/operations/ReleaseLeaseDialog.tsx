/**
 * Release lease, a `confirm` operation of the catalog (magentos-ops): it asks
 * first, with focus on Cancel.
 *
 * The intent gets one idempotency key, made when the user commits to it and
 * reused on every retry, so a retry after a lost answer cannot act twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, scopes } from "@/api/queries";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { taskLabel } from "@/domain/format";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import { TASK_RELEASE } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";
import { Notice, OperationDialog, OperationError, OperationFooter } from "./OperationDialog";

type TaskRef = { id: string; title: string; lease: LeaseResponse | null };

/** Confirm: releases the lease at the epoch this screen shows. */
export function ReleaseLeaseDialog({
  task,
  open,
  onOpenChange,
}: {
  task: TaskRef;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={open} onOpenChange={onOpenChange}>
      {(done) => <ReleaseLease task={task} onDone={done} />}
    </OperationDialog>
  );
}

function ReleaseLease({ task, onDone }: { task: TaskRef; onDone: () => void }) {
  const { agentName } = useWorkspace();
  const queryClient = useQueryClient();
  // Made when the dialog opens, kept across retries of this intent.
  const [key] = useState(() => newIdempotencyKey(TASK_RELEASE.id));
  const epoch = task.lease?.epoch ?? 0;
  const release = useMutation({
    mutationFn: () => api.post(`/v1/tasks/${task.id}/release`, { lease_epoch: epoch }, key),
    onSuccess: () => {
      toast.success(`Lease released on ${taskLabel(task.id)}`, {
        description: `${agentName(task.lease?.holder_id)} lost epoch ${epoch}; the task is ready.`,
      });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      void queryClient.invalidateQueries({ queryKey: keys.task(task.id) });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Release the lease on {taskLabel(task.id)}?</AlertDialogTitle>
      <AlertDialogDescription>
        <b className="text-foreground">{agentName(task.lease?.holder_id)}</b> loses the task. Its
        next call with epoch {epoch} fails with <span className="font-mono">STALE_LEASE</span>; its
        pushed branch stays where it is. The task goes back to Ready.
      </AlertDialogDescription>
      <Notice icon={ShieldCheck} iconClassName="text-status-claimed">
        Fenced by epoch {epoch}. If someone else claimed the task since this page loaded, nothing is
        released.
      </Notice>
      <OperationError call={release} />
      <OperationFooter
        call={release}
        onConfirm={() => release.mutate()}
        label="Release lease"
        retryLabel="Retry release"
        variant="warning-solid"
      />
    </>
  );
}
