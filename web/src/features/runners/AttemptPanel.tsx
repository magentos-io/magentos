/** One task's attempt: its output as it is written, and a box to talk to it. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { useAttemptMessages, useAttemptOutput } from "@/api/attempts";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { taskLabel } from "@/domain/format";
import { TASK_MESSAGE, TASK_RELEASE } from "@/gen/ops";
import type { TaskDetailResponse } from "@/gen/TaskDetailResponse";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

export function AttemptPanel({ task }: { task: string }) {
  const { offers } = useWorkspace();
  const { output, error } = useAttemptOutput(task);
  const messages = useAttemptMessages(task);
  const detail = useQuery({
    queryKey: keys.task(task),
    queryFn: ({ signal }) => api.get<TaskDetailResponse>(`/v1/tasks/${task}`, undefined, signal),
  });
  const [releasing, setReleasing] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  // Stays at the end while the reader is there.
  const following = useRef(true);
  useEffect(() => {
    if (following.current && box.current && output.lines.length > 0) {
      box.current.scrollTop = box.current.scrollHeight;
    }
  }, [output.lines]);
  const sent = (messages.data?.messages ?? []).filter(
    (message) => message.lease_epoch === output.epoch,
  );

  return (
    <Card aria-label="Attempt">
      <CardHeader>
        <CardTitle>
          <Link to="/tasks/$taskId" params={{ taskId: task }}>
            {taskLabel(task)}
          </Link>{" "}
          {detail.data?.title}
        </CardTitle>
        <CardDescription>
          {output.epoch > 0 ? `epoch ${output.epoch}` : "no output yet"}
          {error && ` · ${error}`}
        </CardDescription>
        {detail.data?.lease && offers(TASK_RELEASE) && (
          <Button variant="danger" size="sm" onClick={() => setReleasing(true)}>
            Stop
          </Button>
        )}
      </CardHeader>
      <div
        ref={box}
        onScroll={(event) => {
          const view = event.currentTarget;
          following.current = view.scrollHeight - view.scrollTop - view.clientHeight < 40;
        }}
        className="max-h-[420px] min-h-40 overflow-auto bg-panel px-3.5 py-2 font-mono text-[11px] leading-[17px]"
      >
        {output.lines.length === 0 ? (
          <Empty>Nothing to show. The runner may send no output.</Empty>
        ) : (
          output.lines.map((line) => (
            <div
              key={line.seq}
              className={cn(
                "whitespace-pre-wrap break-all",
                line.source === "runner" && "text-status-claimed",
                line.source === "check" && "text-muted-foreground",
              )}
            >
              {line.text}
            </div>
          ))
        )}
      </div>
      {sent.length > 0 && (
        <ul className="m-0 list-none border-t border-row px-3.5 py-2 text-xs">
          {sent.map((message) => (
            <li key={message.id} className="flex gap-2">
              <span className="text-faint">{message.state}</span>
              <span className="break-all">{message.body}</span>
            </li>
          ))}
        </ul>
      )}
      {output.epoch > 0 && offers(TASK_MESSAGE) && (
        <MessageBox task={task} epoch={output.epoch} />
      )}
      {releasing && detail.data && (
        <ReleaseLeaseDialog task={detail.data} open onOpenChange={setReleasing} />
      )}
    </Card>
  );
}

function MessageBox({ task, epoch }: { task: string; epoch: number }) {
  const queryClient = useQueryClient();
  const [body, setBody] = useState("");
  // One key per message: a retry of the same text cannot send it twice.
  const [key, setKey] = useState(() => newIdempotencyKey(TASK_MESSAGE.id));
  const send = useMutation({
    mutationFn: () => api.post(`/v1/tasks/${task}/messages`, { lease_epoch: epoch, body }, key),
    onSuccess: () => {
      setBody("");
      setKey(newIdempotencyKey(TASK_MESSAGE.id));
      void queryClient.invalidateQueries({ queryKey: keys.attemptMessages(task) });
    },
  });
  return (
    <form
      className="flex flex-col gap-1.5 border-t border-row px-3.5 py-2.5"
      onSubmit={(event) => {
        event.preventDefault();
        if (body.trim()) send.mutate();
      }}
    >
      <div className="flex gap-2">
        <Input
          aria-label="Message to the agent"
          placeholder="Tell the agent something…"
          value={body}
          maxLength={4000}
          onChange={(event) => {
            setBody(event.target.value);
            // Other text is another intent.
            setKey(newIdempotencyKey(TASK_MESSAGE.id));
          }}
        />
        <Button type="submit" disabled={send.isPending || !body.trim()}>
          Send
        </Button>
      </div>
      {send.error && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(send.error)}
        </p>
      )}
    </form>
  );
}
