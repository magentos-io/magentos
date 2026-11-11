/**
 * Requeue task, a `confirm` operation of the catalog (magentos-ops): it asks
 * first, with focus on Cancel, and says what the task's attempt budget
 * becomes.
 *
 * The intent gets one idempotency key, made when the dialog opens and reused
 * on every retry, so a retry after a lost answer cannot requeue twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Gavel } from "lucide-react";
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
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { requeueCommand } from "@/domain/commands";
import { taskLabel } from "@/domain/format";
import { TASK_REQUEUE } from "@/gen/ops";
import type { TaskResponse } from "@/gen/TaskResponse";

type TaskRef = {
  id: string;
  title: string;
  status: string;
  attempts: number;
  max_attempts: number;
};

/** Most attempts one requeue may add; the API refuses more. */
const MOST = 10;

/** Confirm: sends a failed or blocked task back to the queue with more attempts. */
export function RequeueTaskDialog({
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
        <RequeueTask task={task} onDone={() => onOpenChange(false)} />
      </AlertDialogContent>
    </AlertDialog>
  );
}

function RequeueTask({ task, onDone }: { task: TaskRef; onDone: () => void }) {
  const queryClient = useQueryClient();
  const [extra, setExtra] = useState("1");
  // Made when the dialog opens, kept across retries of this intent.
  const [key] = useState(() => newIdempotencyKey(TASK_REQUEUE.id));
  const label = taskLabel(task.id);
  const count = Number(extra);
  const valid = Number.isInteger(count) && count >= 1 && count <= MOST;

  const requeue = useMutation({
    mutationFn: () =>
      api.post<TaskResponse>(`/v1/tasks/${task.id}/requeue`, { extra_attempts: count }, key),
    onSuccess: () => {
      toast.success(`${label} is back in the queue`, {
        description: `An agent may claim it again, with ${count} more attempt${count === 1 ? "" : "s"}.`,
      });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      void queryClient.invalidateQueries({ queryKey: keys.task(task.id) });
      onDone();
    },
  });
  const retry = requeue.error instanceof ApiError && requeue.error.retryable;

  return (
    <>
      <AlertDialogTitle>Requeue {label}?</AlertDialogTitle>
      <AlertDialogDescription>
        <b className="text-foreground">{task.title}</b> is {task.status}. It goes back to Ready and
        an agent may claim it again; the attempts it already used stay used.
      </AlertDialogDescription>

      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span>
          More attempts <span className="text-faint">(1 to {MOST})</span>
        </span>
        <Input
          type="number"
          min={1}
          max={MOST}
          step={1}
          inputMode="numeric"
          value={extra}
          onChange={(event) => setExtra(event.target.value)}
          // A retry repeats the same request under the same key: it cannot change.
          readOnly={requeue.isPending || requeue.isError}
          aria-invalid={!valid}
          className="h-[34px] w-24 bg-panel font-mono text-[13px]"
        />
      </label>
      <p className="m-0 text-xs text-soft">
        Attempts{" "}
        <span className="font-mono text-foreground">
          {task.attempts}/{task.max_attempts}
        </span>{" "}
        →{" "}
        <span className="font-mono text-foreground">
          {task.attempts}/{valid ? task.attempts + count : "?"}
        </span>
      </p>

      {TASK_REQUEUE.intervention && (
        <div className="flex gap-2 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs leading-[18px] text-muted-foreground">
          <Gavel className="mt-px size-4 text-status-validating" aria-hidden />
          <span>
            Counts as an intervention: the pilot measures how often an operator steps in per change
            merged.
          </span>
        </div>
      )}

      <p className="m-0 break-all font-mono text-[11px] leading-[17px] text-faint">
        $ {requeueCommand(task.id, valid ? count : 1)}
      </p>

      {requeue.error && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(requeue.error)}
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
          disabled={!valid || requeue.isPending || (requeue.isError && !retry)}
          onClick={() => requeue.mutate()}
        >
          {retry ? "Retry requeue" : "Requeue task"}
        </Button>
      </DialogFooter>
    </>
  );
}
