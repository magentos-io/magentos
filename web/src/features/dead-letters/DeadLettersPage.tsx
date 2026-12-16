/**
 * The outbox deliveries the worker gave up on, newest first, and the action
 * that sends one back with a fresh set of attempts. Reading and retrying are
 * an administrator's, as the API rules.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { RefreshCw } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useDeadLetters } from "@/api/queries";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
} from "@/components/operations/OperationDialog";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { retryDeadLetterCommand } from "@/domain/commands";
import { deadLetterTarget, destinationCounts, destinationLabel } from "@/domain/dead-letters";
import { age, dateTime } from "@/domain/format";
import type { DeadLetterResponse } from "@/gen/DeadLetterResponse";
import { DELIVERY_RETRY } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";

const cell = "border-b border-row px-3.5 py-2.5 align-top";

export function DeadLettersPage() {
  const { offers } = useWorkspace();
  const manages = offers(DELIVERY_RETRY);
  const letters = useDeadLetters(manages);
  const [retrying, setRetrying] = useState<DeadLetterResponse | null>(null);

  if (!manages) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>Dead letters are an administrator's (io.magentos.delivery.manage).</Empty>
      </div>
    );
  }

  const list = letters.data?.dead_letters ?? [];

  return (
    <div className="flex flex-col">
      <header className="flex flex-wrap items-end justify-between gap-4 border-b border-border px-[clamp(16px,3vw,40px)] pt-[18px] pb-4">
        <div className="min-w-0">
          <div className="mb-1 text-xs text-muted-foreground">Audit</div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Dead letters</h1>
          <p className="m-0 mt-1 max-w-[720px] text-xs leading-[18px] text-muted-foreground">
            Deliveries the worker stopped trying after its last attempt failed. Fix the cause, then
            send one back: it gets a fresh set of attempts.
          </p>
        </div>
        <Button
          size="lg"
          onClick={() => void letters.refetch()}
          disabled={letters.isFetching}
          aria-label="Read the dead letters again"
        >
          <RefreshCw
            className={letters.isFetching ? "size-4 animate-spin" : "size-4"}
            aria-hidden
          />
          Refresh
        </Button>
      </header>

      <div className="flex flex-col gap-4 px-[clamp(16px,3vw,40px)] pt-6 pb-16">
        {list.length > 0 && (
          <ul className="m-0 flex list-none flex-wrap gap-2 p-0" aria-label="By destination">
            {destinationCounts(list).map(({ destination, count }) => (
              <li
                key={destination}
                className="rounded-full border border-border-strong px-2.5 font-mono text-[11px] leading-6 text-soft"
              >
                {destinationLabel(destination)} · {count}
              </li>
            ))}
          </ul>
        )}
        <Card>
          {letters.isPending ? (
            <Empty>Loading dead letters…</Empty>
          ) : letters.isError ? (
            <Empty>
              <span role="alert">{describeError(letters.error)}</span>
            </Empty>
          ) : list.length === 0 ? (
            <Empty>No dead letter: the worker delivered everything it was given.</Empty>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[820px] border-collapse text-xs">
                <thead>
                  <tr className="text-left text-[11px] font-semibold text-faint">
                    <th className="border-b border-row px-3.5 py-2 font-semibold">GAVE UP</th>
                    <th className="border-b border-row px-3.5 py-2 font-semibold">DESTINATION</th>
                    <th className="border-b border-row px-3.5 py-2 font-semibold">EVENT</th>
                    <th className="border-b border-row px-3.5 py-2 font-semibold">RESOURCE</th>
                    <th className="border-b border-row px-3.5 py-2 font-semibold">ATTEMPTS</th>
                    <th className="border-b border-row px-3.5 py-2 font-semibold">LAST ERROR</th>
                    <th className="border-b border-row px-3.5 py-2">
                      <span className="sr-only">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((letter) => (
                    <tr key={letter.id}>
                      <td
                        className={`${cell} whitespace-nowrap text-muted-foreground`}
                        title={dateTime(letter.dead_lettered_at)}
                      >
                        {age(letter.dead_lettered_at)} ago
                      </td>
                      <td className={`${cell} font-mono text-foreground`}>
                        {destinationLabel(letter.destination)}
                      </td>
                      <td className={`${cell} font-mono text-muted-foreground`}>
                        {letter.event_type}
                      </td>
                      <td className={`${cell} whitespace-nowrap font-mono`}>
                        <Resource letter={letter} />
                      </td>
                      <td className={`${cell} font-mono text-muted-foreground`}>
                        {letter.attempts}
                      </td>
                      <td className={`${cell} max-w-[360px] text-muted-foreground`}>
                        {letter.last_error ? (
                          <details>
                            <summary className="cursor-pointer truncate">
                              {letter.last_error.split("\n")[0]}
                            </summary>
                            <pre className="m-0 mt-1.5 whitespace-pre-wrap break-all font-mono text-[11px] text-soft">
                              {letter.last_error}
                            </pre>
                          </details>
                        ) : (
                          "—"
                        )}
                      </td>
                      <td className={`${cell} text-right`}>
                        <Button size="sm" onClick={() => setRetrying(letter)}>
                          Retry
                        </Button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      </div>

      <OperationDialog
        open={retrying !== null}
        onOpenChange={(open) => {
          if (!open) setRetrying(null);
        }}
      >
        {(done) => retrying && <RetryDeadLetter letter={retrying} onDone={done} />}
      </OperationDialog>
    </div>
  );
}

function Resource({ letter }: { letter: DeadLetterResponse }) {
  const target = deadLetterTarget(letter);
  const title = `${letter.aggregate_type} ${letter.aggregate_id}`;
  if (target.kind === "task") {
    return (
      <Link to="/tasks/$taskId" params={{ taskId: target.id }} title={title}>
        {target.label}
      </Link>
    );
  }
  if (target.kind === "change") {
    return (
      <Link to="/changes" search={{ change: target.id }} title={title}>
        {target.label}
      </Link>
    );
  }
  return (
    <span className="text-muted-foreground" title={title}>
      {target.label}
    </span>
  );
}

function RetryDeadLetter({ letter, onDone }: { letter: DeadLetterResponse; onDone: () => void }) {
  const queryClient = useQueryClient();
  // Made when the dialog opens, kept across retries of this intent.
  const [key] = useState(() => newIdempotencyKey(DELIVERY_RETRY.id));
  const retry = useMutation({
    mutationFn: () =>
      api.post<DeadLetterResponse>(`/v1/dead-letters/${letter.id}/retry`, undefined, key),
    onSuccess: () => {
      toast.success("Sent back to the worker", {
        description: `${destinationLabel(letter.destination)} gets ${letter.event_type} again.`,
      });
      void queryClient.invalidateQueries({ queryKey: keys.deadLetters });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Retry this delivery?</AlertDialogTitle>
      <AlertDialogDescription>
        The worker hands <span className="font-mono text-foreground">{letter.event_type}</span> to{" "}
        <span className="font-mono text-foreground">{destinationLabel(letter.destination)}</span>{" "}
        again, with a fresh set of attempts. If the cause is still there, it ends up here again.
      </AlertDialogDescription>
      <CommandLine>{retryDeadLetterCommand(letter.id)}</CommandLine>
      <OperationError call={retry} />
      <OperationFooter
        call={retry}
        onConfirm={() => retry.mutate()}
        label="Retry delivery"
        retryLabel="Retry again"
        variant="primary"
      />
    </>
  );
}
