/**
 * What every operation dialog shares: the frame that opens it, the line that
 * shows an error, the footer that cancels or confirms, and the notices and
 * command line a dialog may show. A dialog keeps what is its own: the title,
 * the fields, the mutation, and what it invalidates.
 *
 * The footer holds the retry rule. After a failed call the dialog does not let
 * the user change the request: a retry repeats it under the same idempotency
 * key, and only an error the API marks `retryable` offers one.
 */
import { Gavel } from "lucide-react";
import type { ComponentProps, ComponentType, ReactNode } from "react";
import { ApiError, describeError } from "@/api/client";
import { Button } from "@/components/ui/button";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  DialogClose,
  DialogFooter,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { cn } from "@/lib/utils";

/**
 * The frame of a confirm or destructive operation. `children` is built on
 * every opening, so each opening is a new intent with a new idempotency key;
 * it receives the call that closes the dialog.
 */
export function OperationDialog({
  open,
  onOpenChange,
  destructive = false,
  className,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  destructive?: boolean;
  className?: string;
  children: (done: () => void) => ReactNode;
}) {
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent className={cn(destructive && "border-destructive-border", className)}>
        {children(() => onOpenChange(false))}
      </AlertDialogContent>
    </AlertDialog>
  );
}

/** The part of a mutation the footer and the error line read. */
type Call = { isPending: boolean; isError: boolean; error: unknown };

/** Whether the failed call may be sent again: only if the API says so. */
function retryable(call: Call): boolean {
  return call.error instanceof ApiError && call.error.retryable;
}

/** The error of the call, or a `problem` with the form that stops it from being sent. */
export function OperationError({ call, problem }: { call: Call; problem?: string | null }) {
  if (!problem && !call.error) return null;
  return (
    <p role="alert" className="m-0 text-xs text-destructive">
      {problem ?? describeError(call.error)}
    </p>
  );
}

/**
 * Cancel, and the button that sends the request. The button is off while the
 * call is out, after an error that is not worth a retry, and when `disabled`.
 */
export function OperationFooter({
  call,
  onConfirm,
  label,
  retryLabel,
  variant,
  disabled = false,
  plain = false,
}: {
  call: Call;
  onConfirm: () => void;
  label: string;
  retryLabel: string;
  variant: ComponentProps<typeof Button>["variant"];
  disabled?: boolean;
  /** The dialog is a plain `Dialog`, not an `AlertDialog`. */
  plain?: boolean;
}) {
  const retry = retryable(call);
  const Cancel = plain ? DialogClose : AlertDialogCancel;
  return (
    <DialogFooter>
      <Cancel asChild>
        <Button size="lg">
          Cancel <Kbd>Esc</Kbd>
        </Button>
      </Cancel>
      <Button
        size="lg"
        variant={variant}
        disabled={disabled || (call.isError && !retry)}
        loading={call.isPending}
        onClick={onConfirm}
      >
        {retry ? retryLabel : label}
      </Button>
    </DialogFooter>
  );
}

/** The CLI command that does the same, for whoever prefers the terminal. */
export function CommandLine({ children }: { children: ReactNode }) {
  return (
    <p className="m-0 break-all font-mono text-[11px] leading-[17px] text-faint">$ {children}</p>
  );
}

/** A boxed remark with an icon. */
export function Notice({
  icon: Icon,
  iconClassName,
  children,
}: {
  icon: ComponentType<{ className?: string; "aria-hidden"?: boolean }>;
  iconClassName: string;
  children: ReactNode;
}) {
  return (
    <div className="flex gap-2 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs leading-[18px] text-muted-foreground">
      <Icon className={cn("mt-px size-4", iconClassName)} aria-hidden />
      <span>{children}</span>
    </div>
  );
}

/** Says the operation counts in the pilot's intervention rate. */
export function InterventionNotice() {
  return (
    <Notice icon={Gavel} iconClassName="text-status-validating">
      Counts as an intervention: the pilot measures how often an operator steps in per change
      merged.
    </Notice>
  );
}

/** Wants `expected` typed before a destructive operation may go on. */
export function TypedConfirmation({
  expected,
  value,
  onChange,
}: {
  expected: string;
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className="flex flex-col gap-1.5 text-xs text-soft">
      <span>
        Type <span className="font-mono text-foreground">{expected}</span> to confirm
      </span>
      <Input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        aria-invalid={value.length > 0 && value !== expected}
        autoComplete="off"
        spellCheck={false}
        className="h-[34px] bg-panel font-mono text-[13px]"
      />
    </label>
  );
}
