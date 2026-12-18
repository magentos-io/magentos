/**
 * The small pieces every kind of the inventory draws the same way: a status,
 * a failure, a header of the open item, the bar of unsaved changes, what a
 * scan found, and the confirmation of a delete.
 */
import { CircleAlert, CircleCheck, TriangleAlert } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Tag } from "@/components/ui/tag";
import { cn } from "@/lib/utils";

/** Approved texts reach agents; drafts do not. */
export function StatusBadge({ status }: { status: "draft" | "approved" }) {
  return (
    <Tag
      className={cn(
        status === "approved"
          ? "border-status-done text-status-done"
          : "border-status-validating text-status-validating",
      )}
    >
      {status === "approved" ? "Approved" : "Draft"}
    </Tag>
  );
}

/** What went wrong, read out as it appears. */
export function Failure({ children }: { children: ReactNode }) {
  if (!children) return null;
  return (
    <p
      role="alert"
      className="m-0 flex items-start gap-1.5 rounded-lg border border-destructive-border bg-destructive/5 px-3 py-2 text-xs text-destructive"
    >
      <CircleAlert className="mt-px size-3.5 flex-none" aria-hidden />
      <span>{children}</span>
    </p>
  );
}

/** The top of the open item: its name, its badges, a line about it, and its own actions. */
export function ItemHeader({
  title,
  badges,
  meta,
  actions,
}: {
  title: ReactNode;
  badges?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="flex flex-wrap items-start justify-between gap-3">
      <div className="flex min-w-0 flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="m-0 min-w-0 truncate text-lg leading-tight font-semibold">{title}</h2>
          {badges}
        </div>
        {meta && <p className="m-0 text-xs text-muted-foreground">{meta}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </header>
  );
}

/**
 * Unsaved changes, held under the editor until they are saved or dropped: the
 * one place an edit is committed, so no Save button sits idle elsewhere.
 */
export function PendingBar({
  message,
  saveLabel = "Save",
  onSave,
  onDiscard,
  disabled = false,
  busy = false,
}: {
  message: ReactNode;
  saveLabel?: string;
  onSave: () => void;
  onDiscard: () => void;
  disabled?: boolean;
  busy?: boolean;
}) {
  return (
    <section
      aria-label="Unsaved changes"
      className="sticky bottom-3 z-10 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border-strong bg-surface px-3.5 py-2.5 shadow-[0_8px_24px_rgba(20,22,27,0.12)]"
    >
      <span className="text-xs">{message}</span>
      <div className="flex gap-2">
        <Button size="sm" variant="ghost" onClick={onDiscard}>
          Discard
        </Button>
        <Button size="sm" variant="primary" disabled={disabled} loading={busy} onClick={onSave}>
          {saveLabel}
        </Button>
      </div>
    </section>
  );
}

type Finding = { severity: string; message: string; line: number | null };

/** What the scan of a text found, each by its line; the editor shades the same lines. */
export function ScanFindings({
  findings,
  pending = false,
}: {
  findings: readonly Finding[];
  pending?: boolean;
}) {
  return (
    <section aria-label="Scan" className="flex flex-col gap-1.5">
      <h3 className="m-0 flex items-center gap-1.5 text-[13px] font-semibold">
        {!pending && findings.length === 0 && (
          <CircleCheck className="size-3.5 text-status-done" aria-hidden />
        )}
        Scan
        <span className="font-normal text-muted-foreground">
          {pending
            ? "· scanning…"
            : findings.length === 0
              ? "· nothing found"
              : `· ${findings.length} finding(s), shaded in the text`}
        </span>
      </h3>
      {findings.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {findings.map((finding) => {
            const blocks = finding.severity === "block";
            return (
              <li
                key={`${finding.line}:${finding.message}`}
                className={cn(
                  "flex items-start gap-2 rounded-md px-2 py-1.5 text-xs",
                  blocks ? "bg-destructive/5 text-destructive" : "bg-status-validating/10",
                )}
              >
                {blocks ? (
                  <CircleAlert className="mt-px size-3.5 flex-none" aria-hidden />
                ) : (
                  <TriangleAlert
                    className="mt-px size-3.5 flex-none text-status-validating"
                    aria-hidden
                  />
                )}
                <span className="w-12 flex-none font-mono text-muted-foreground">
                  {finding.line ? `line ${finding.line}` : "—"}
                </span>
                <span>
                  <span className="font-semibold">{blocks ? "Blocks approval" : "Look at"}:</span>{" "}
                  {finding.message}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** Asks before a delete, saying what goes with it. */
export function ConfirmDelete({
  open,
  onOpenChange,
  name,
  consequence,
  onConfirm,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  name: string;
  consequence: ReactNode;
  onConfirm: () => void;
}) {
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent>
        <AlertDialogTitle>Delete {name}?</AlertDialogTitle>
        <AlertDialogDescription>{consequence}</AlertDialogDescription>
        <DialogFooter>
          <AlertDialogCancel asChild>
            <Button>Keep it</Button>
          </AlertDialogCancel>
          <AlertDialogAction asChild>
            <Button variant="danger-solid" onClick={onConfirm}>
              Delete
            </Button>
          </AlertDialogAction>
        </DialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
