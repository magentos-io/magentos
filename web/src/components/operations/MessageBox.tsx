/** The box that sends a message to an agent's attempt. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { TASK_MESSAGE } from "@/gen/ops";
import { cn } from "@/lib/utils";

export function MessageBox({
  task,
  epoch,
  agentName,
  placeholder,
  quick = [],
  large = false,
}: {
  task: string;
  epoch: number;
  agentName: string;
  placeholder?: string;
  /** Replies offered in one click: they fill the box, they do not send. */
  quick?: readonly string[];
  /** The Discussions' composer, taller than the panel's. */
  large?: boolean;
}) {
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
  const write = (text: string) => {
    setBody(text);
    // Other text is another intent.
    setKey(newIdempotencyKey(TASK_MESSAGE.id));
  };
  return (
    <form
      className="flex flex-col gap-2.5"
      onSubmit={(event) => {
        event.preventDefault();
        if (body.trim() && !send.isPending) send.mutate();
      }}
    >
      {quick.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {quick.map((text) => (
            <button
              key={text}
              type="button"
              onClick={() => write(text)}
              className="min-h-8 cursor-pointer rounded-full border border-border bg-surface px-3 font-[inherit] text-xs text-soft hover:bg-surface-2"
            >
              {text}
            </button>
          ))}
        </div>
      )}
      <div className="flex gap-2">
        <input
          aria-label={`Message to ${agentName}`}
          placeholder={placeholder ?? `Write to ${agentName}…`}
          value={body}
          maxLength={4000}
          onChange={(event) => write(event.target.value)}
          className={cn(
            "box-border min-w-0 flex-1 border border-border bg-surface px-3.5 font-[inherit] text-sm text-foreground",
            large ? "h-12 rounded-xl" : "h-11 rounded-[10px]",
          )}
        />
        <button
          type="submit"
          disabled={send.isPending || !body.trim()}
          className={cn(
            "cursor-pointer border-0 bg-primary px-[18px] font-[inherit] text-sm font-semibold text-white disabled:cursor-not-allowed disabled:opacity-60",
            large ? "h-12 rounded-xl" : "h-11 rounded-[10px]",
          )}
        >
          Send
        </button>
      </div>
      {send.error ? (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(send.error)}
        </p>
      ) : (
        large && (
          <span className="text-[11px] text-muted-foreground">
            Your message reaches the agent at its next round, without stopping it. Its replies are
            read from its output.
          </span>
        )
      )}
    </form>
  );
}
