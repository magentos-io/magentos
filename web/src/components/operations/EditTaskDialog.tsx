/**
 * Edit task, a `safe` operation of the catalog (magentos-ops): the title,
 * full description, and priority of a task. Only what changed is sent, so an
 * edit cannot undo another made meanwhile to a field it left alone.
 *
 * The intent gets one idempotency key, made when the dialog opens and reused
 * on every retry, so a retry after a lost answer applies the edit once.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, scopes } from "@/api/queries";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { updateTaskCommand } from "@/domain/commands";
import { taskLabel } from "@/domain/format";
import { TASK_UPDATE } from "@/gen/ops";
import type { TaskResponse } from "@/gen/TaskResponse";
import type { UpdateTaskRequest } from "@/gen/UpdateTaskRequest";

type TaskRef = Pick<TaskResponse, "id" | "title" | "description" | "priority">;

/** Bounds the API holds a priority to. */
const LOWEST = -100;
const HIGHEST = 100;
/** Longest description the API accepts, in characters: a GitHub issue body. */
const LONGEST = 65_536;

/** Changes what a task asks for. */
export function EditTaskDialog({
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
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-2xl">
        <EditTask task={task} onDone={() => onOpenChange(false)} />
      </DialogContent>
    </Dialog>
  );
}

function EditTask({ task, onDone }: { task: TaskRef; onDone: () => void }) {
  const queryClient = useQueryClient();
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [priority, setPriority] = useState(String(task.priority));
  const [key] = useState(() => newIdempotencyKey(TASK_UPDATE.id));
  const label = taskLabel(task.id);

  const level = Number(priority);
  const change: UpdateTaskRequest = {
    title: title.trim() !== task.title ? title.trim() : undefined,
    description: description !== task.description ? description : undefined,
    priority: level !== task.priority ? level : undefined,
  };
  const changed = Object.values(change).some((value) => value !== undefined);
  const problem =
    title.trim() === ""
      ? "A task needs a title."
      : !Number.isInteger(level) || level < LOWEST || level > HIGHEST
        ? `The priority goes from ${LOWEST} to ${HIGHEST}.`
        : [...description].length > LONGEST
          ? `The description holds at most ${LONGEST.toLocaleString()} characters.`
          : null;

  const edit = useMutation({
    mutationFn: () => api.patch<TaskResponse>(`/v1/tasks/${task.id}`, change, key),
    onSuccess: () => {
      toast.success(`${label} is updated`, {
        description: "An agent holding it reads the new text at its next task_get.",
      });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      void queryClient.invalidateQueries({ queryKey: keys.task(task.id) });
      onDone();
    },
  });
  const retry = edit.error instanceof ApiError && edit.error.retryable;
  // A retry repeats the same request under the same key: it cannot change.
  const frozen = edit.isPending || edit.isError;

  return (
    <>
      <DialogTitle>Edit {label}</DialogTitle>
      <DialogDescription>
        What the agent reads when it takes the task. Higher is more urgent.
      </DialogDescription>

      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span>Title</span>
        <Input
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          readOnly={frozen}
          className="h-[34px] bg-panel text-[13px]"
        />
      </label>
      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span>Description</span>
        <textarea
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          readOnly={frozen}
          rows={10}
          placeholder="What to do, what done looks like, what not to touch."
          className="min-h-40 resize-y rounded-md border border-border bg-panel px-2.5 py-2 font-mono text-[12px] leading-[18px] text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        />
      </label>
      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span>
          Priority{" "}
          <span className="text-faint">
            ({LOWEST} to {HIGHEST})
          </span>
        </span>
        <Input
          type="number"
          min={LOWEST}
          max={HIGHEST}
          step={1}
          inputMode="numeric"
          value={priority}
          onChange={(event) => setPriority(event.target.value)}
          readOnly={frozen}
          className="h-[34px] w-24 bg-panel font-mono text-[13px]"
        />
      </label>

      <p className="m-0 break-all font-mono text-[11px] leading-[17px] text-faint">
        $ {updateTaskCommand(task.id, change)}
      </p>

      {(problem || edit.error) && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {problem ?? describeError(edit.error)}
        </p>
      )}
      <DialogFooter>
        <DialogClose asChild>
          <Button size="lg">
            Cancel <Kbd>Esc</Kbd>
          </Button>
        </DialogClose>
        <Button
          size="lg"
          variant="primary"
          disabled={!changed || problem !== null || edit.isPending || (edit.isError && !retry)}
          onClick={() => edit.mutate()}
        >
          {retry ? "Retry edit" : "Save"}
        </Button>
      </DialogFooter>
    </>
  );
}
