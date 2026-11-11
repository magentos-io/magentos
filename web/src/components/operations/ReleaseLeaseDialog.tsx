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
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, scopes } from "@/api/queries";
import { Button } from "@/components/ui/button";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import { taskLabel } from "@/domain/format";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import { TASK_RELEASE } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";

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
  // The content mounts on every opening, so each opening is a new intent.
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent>
        <ReleaseLease task={task} onDone={() => onOpenChange(false)} />
      </AlertDialogContent>
    </AlertDialog>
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
  const retry = release.error instanceof ApiError && release.error.retryable;

  return (
    <>
      <AlertDialogTitle>Release the lease on {taskLabel(task.id)}?</AlertDialogTitle>
      <AlertDialogDescription>
        <b className="text-foreground">{agentName(task.lease?.holder_id)}</b> loses the task. Its
        next call with epoch {epoch} fails with <span className="font-mono">STALE_LEASE</span>; its
        pushed branch stays where it is. The task goes back to Ready.
      </AlertDialogDescription>
      <div className="flex gap-2 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs leading-[18px] text-muted-foreground">
        <ShieldCheck className="mt-px size-4 text-status-claimed" aria-hidden />
        <span>
          Fenced by epoch {epoch}. If someone else claimed the task since this page loaded, nothing
          is released.
        </span>
      </div>
      {release.error && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(release.error)}
        </p>
      )}
      <DialogFooter>
        <AlertDialogCancel asChild>
          <Button size="lg">
            Cancel <Kbd>Esc</Kbd>
          </Button>
        </AlertDialogCancel>
        <Button
          size="lg"
          variant="warning-solid"
          disabled={release.isPending || (release.isError && !retry)}
          onClick={() => release.mutate()}
        >
          {retry ? "Retry release" : "Release lease"}
        </Button>
      </DialogFooter>
    </>
  );
}
