/**
 * Delete task, a `destructive` operation of the catalog (magentos-ops): it
 * asks, names what is lost, and wants the target typed.
 *
 * The intent gets one idempotency key, made when the user commits to it and
 * reused on every retry, so a retry after a lost answer cannot act twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, scopes, useTags, useTaskChanges, useTree } from "@/api/queries";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { taskLabel } from "@/domain/format";
import type { DeleteResourceResponse } from "@/gen/DeleteResourceResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import { TASK_DELETE } from "@/gen/ops";
import {
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "./OperationDialog";

type TaskRef = { id: string; title: string; lease: LeaseResponse | null };

/** Destructive: deletes a task once its short ID is typed, naming what goes. */
export function DeleteTaskDialog({
  task,
  open,
  onOpenChange,
}: {
  task: TaskRef;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={open} onOpenChange={onOpenChange} destructive>
      {(done) => <DeleteTask task={task} onDone={done} />}
    </OperationDialog>
  );
}

function DeleteTask({ task, onDone }: { task: TaskRef; onDone: () => void }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(TASK_DELETE.id));
  // Fetched when the dialog opens, so the list is never a guess.
  const tree = useTree("task", task.id, true);
  const changes = useTaskChanges(task.id);
  const tags = useTags("task", task.id);
  const label = taskLabel(task.id);
  const changeCount = changes.data?.changes.length ?? 0;
  const lost = [
    { what: `Task · ${tree.data?.root.name ?? task.title}`, n: "1" },
    ...(task.lease ? [{ what: `Leases (up to epoch ${task.lease.epoch})`, n: "all" }] : []),
    ...(changeCount > 0 ? [{ what: "Changes", n: String(changeCount) }] : []),
    ...((tags.data?.tags.length ?? 0) > 0
      ? [{ what: "Tags", n: String(tags.data?.tags.length) }]
      : []),
  ];
  const remove = useMutation({
    mutationFn: () =>
      api.delete<DeleteResourceResponse>(`/v1/tasks/${task.id}`, key, {
        // Leases and changes are the task's own records; the list names them.
        force: task.lease !== null || changeCount > 0 ? true : undefined,
      }),
    onSuccess: () => {
      toast.success(`${label} deleted`);
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      void queryClient.invalidateQueries({ queryKey: scopes.changes });
      queryClient.removeQueries({ queryKey: keys.task(task.id) });
      onDone();
      void navigate({ to: "/tasks" });
    },
  });
  const loading = tree.isPending || changes.isPending || tags.isPending;

  return (
    <>
      <AlertDialogTitle>Delete {label} for good?</AlertDialogTitle>
      <AlertDialogDescription>
        This cannot be undone. These records go with it:
      </AlertDialogDescription>
      <ul className="m-0 flex list-none flex-col gap-1.5 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs">
        {loading ? (
          <li className="text-muted-foreground">Reading what the task holds…</li>
        ) : (
          lost.map((item) => (
            <li key={item.what} className="grid grid-cols-[16px_1fr_auto] items-center gap-2">
              <span className="text-destructive" aria-hidden>
                −
              </span>
              <span className="text-foreground">{item.what}</span>
              <span className="font-mono text-muted-foreground">{item.n}</span>
            </li>
          ))
        )}
      </ul>
      <TypedConfirmation expected={label} value={typed} onChange={setTyped} />
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Delete task"
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={loading || typed !== label}
      />
    </>
  );
}
