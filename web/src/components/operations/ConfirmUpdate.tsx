/**
 * The dialog of a `confirm` operation that changes fields of one resource,
 * such as a project's lease cap or a repository's merge method: it lists each
 * field as it is and as it will be, then sends one request.
 *
 * The intent gets one idempotency key when the dialog opens, reused on every
 * retry, so a retry after a lost answer cannot act twice.
 */
import { useMutation } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";
import { newIdempotencyKey } from "@/api/idempotency";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import type { OperationSpec } from "@/gen/ops";
import { CommandLine, OperationDialog, OperationError, OperationFooter } from "./OperationDialog";

export type FieldUpdate = { label: string; from: string; to: string };

export function ConfirmUpdate({
  spec,
  title,
  description,
  updates,
  command,
  confirmLabel,
  send,
  onSent,
  onCancel,
}: {
  spec: OperationSpec;
  title: string;
  description?: ReactNode;
  /** What changes; the dialog is closed while this is null. */
  updates: FieldUpdate[] | null;
  command: string;
  confirmLabel: string;
  send: (idempotencyKey: string) => Promise<unknown>;
  onSent: () => void;
  onCancel: () => void;
}) {
  return (
    <OperationDialog
      open={updates !== null}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      {() => (
        <Confirm
          spec={spec}
          title={title}
          description={description}
          updates={updates ?? []}
          command={command}
          confirmLabel={confirmLabel}
          send={send}
          onSent={onSent}
        />
      )}
    </OperationDialog>
  );
}

function Confirm({
  spec,
  title,
  description,
  updates,
  command,
  confirmLabel,
  send,
  onSent,
}: {
  spec: OperationSpec;
  title: string;
  description?: ReactNode;
  updates: FieldUpdate[];
  command: string;
  confirmLabel: string;
  send: (idempotencyKey: string) => Promise<unknown>;
  onSent: () => void;
}) {
  const [key] = useState(() => newIdempotencyKey(spec.id));
  const call = useMutation({ mutationFn: () => send(key), onSuccess: onSent });
  return (
    <>
      <AlertDialogTitle>{title}</AlertDialogTitle>
      {description && <AlertDialogDescription>{description}</AlertDialogDescription>}
      <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs">
        {updates.map((update) => (
          <div key={update.label} className="contents">
            <dt className="text-muted-foreground">{update.label}</dt>
            <dd className="m-0 font-mono">
              <span className="text-faint line-through">{update.from}</span>{" "}
              <span aria-hidden>→</span>
              <span className="sr-only">becomes</span>{" "}
              <span className="text-foreground">{update.to}</span>
            </dd>
          </div>
        ))}
      </dl>
      <CommandLine>{command}</CommandLine>
      <OperationError call={call} />
      <OperationFooter
        call={call}
        onConfirm={() => call.mutate()}
        label={confirmLabel}
        retryLabel="Retry"
        variant="primary"
      />
    </>
  );
}
