/**
 * Approve change and Reject change, `confirm` operations of the catalog
 * (magentos-ops): they ask first, with focus on Cancel, and take a note for
 * the record.
 *
 * The intent gets one idempotency key, made when the dialog opens and reused
 * on every retry, so a retry after a lost answer cannot review twice. The
 * API's answer is the change's new integration, which replaces the one shown.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Gavel } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, scopes, useChangeIntegration } from "@/api/queries";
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
import { changeLabel } from "@/domain/format";
import { approvalOutlook, reviewCommand } from "@/domain/integration";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import { CHANGE_APPROVE, CHANGE_REJECT } from "@/gen/ops";

export type Verdict = "approve" | "reject";

type ChangeRef = { id: string; task_id: string; branch: string };

/** Longest note the API takes, in characters. */
const MAX_NOTE = 2000;

const SPEC = { approve: CHANGE_APPROVE, reject: CHANGE_REJECT } as const;

/** Confirm: gives `verdict` on an open change, with an optional note. */
export function ReviewChangeDialog({
  change,
  verdict,
  open,
  onOpenChange,
}: {
  change: ChangeRef;
  verdict: Verdict;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  // The content mounts on every opening, so each opening is a new intent.
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent className="max-w-[460px]">
        <ReviewChange change={change} verdict={verdict} onDone={() => onOpenChange(false)} />
      </AlertDialogContent>
    </AlertDialog>
  );
}

function ReviewChange({
  change,
  verdict,
  onDone,
}: {
  change: ChangeRef;
  verdict: Verdict;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const spec = SPEC[verdict];
  const approving = verdict === "approve";
  const [note, setNote] = useState("");
  // Made when the dialog opens, kept across retries of this intent.
  const [key] = useState(() => newIdempotencyKey(spec.id));
  const integration = useChangeIntegration(change.id);
  const label = changeLabel(change.id);
  const text = note.trim() || null;

  const review = useMutation({
    mutationFn: () =>
      api.post<ChangeIntegrationResponse>(
        `/v1/changes/${change.id}/${verdict}`,
        text === null ? {} : { note: text },
        key,
      ),
    onSuccess: (standing) => {
      queryClient.setQueryData(keys.integration(change.id), standing);
      toast.success(approving ? `${label} approved` : `${label} rejected`, {
        description: approving
          ? "The worker merges it once its checks pass and the policy has its approvals."
          : "The change is over; its task goes back to the queue while it has attempts left.",
      });
      void queryClient.invalidateQueries({ queryKey: scopes.changes });
      void queryClient.invalidateQueries({ queryKey: keys.change(change.id) });
      void queryClient.invalidateQueries({ queryKey: keys.task(change.task_id) });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      onDone();
    },
  });
  const retry = review.error instanceof ApiError && review.error.retryable;
  const outlook = integration.data ? approvalOutlook(integration.data) : null;

  return (
    <>
      <AlertDialogTitle>
        {approving ? "Approve" : "Reject"} {label}?
      </AlertDialogTitle>
      <AlertDialogDescription>
        {approving ? (
          <>
            Your approval goes on the record. The worker merges{" "}
            <span className="font-mono">{change.branch}</span> once its checks pass and the
            repository's policy has the approvals it requires.
          </>
        ) : (
          <>
            Rejecting ends this change. Its task goes back to the queue while it has attempts left;
            the agent's pushed branch <span className="font-mono">{change.branch}</span> stays where
            it is.
          </>
        )}
      </AlertDialogDescription>

      {approving && outlook && (
        <p className="m-0 text-xs text-soft">
          With yours that is{" "}
          <b className={outlook.enough ? "text-status-done" : "text-status-validating"}>
            {outlook.afterApproval} of {outlook.required}
          </b>{" "}
          approvals
          {outlook.enough
            ? "."
            : `: the worker waits for ${outlook.required - outlook.afterApproval} more.`}
        </p>
      )}

      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span>
          Note <span className="text-faint">(optional, for the record)</span>
        </span>
        <Input
          value={note}
          onChange={(event) => setNote(event.target.value)}
          maxLength={MAX_NOTE}
          // A retry repeats the same request under the same key: its note cannot change.
          readOnly={review.isPending || review.isError}
          autoComplete="off"
          placeholder={approving ? "what you checked" : "what is wrong"}
          className="h-[34px] bg-panel text-[13px]"
        />
      </label>

      {spec.intervention && (
        <div className="flex gap-2 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs leading-[18px] text-muted-foreground">
          <Gavel className="mt-px size-4 text-status-validating" aria-hidden />
          <span>
            Counts as an intervention: the pilot measures how often an operator steps in per change
            merged.
          </span>
        </div>
      )}

      <p className="m-0 break-all font-mono text-[11px] leading-[17px] text-faint">
        $ {reviewCommand(verdict, change.id, text)}
      </p>

      {review.error && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(review.error)}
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
          variant={approving ? "primary" : "warning-solid"}
          disabled={review.isPending || (review.isError && !retry)}
          onClick={() => review.mutate()}
        >
          {retry ? `Retry ${verdict}` : approving ? "Approve change" : "Reject change"}
        </Button>
      </DialogFooter>
    </>
  );
}
