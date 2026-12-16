/**
 * What agents did to check a change: the checks of its test, each as it ends,
 * and the reviews toward its quorum. It asks again while the change is open,
 * so a test is followed as it runs.
 */
import { useChangeVerification } from "@/api/queries";
import type { ChangeVerificationResponse } from "@/gen/ChangeVerificationResponse";
import type { VerificationCheckStatus } from "@/gen/VerificationCheckStatus";
import { cn } from "@/lib/utils";

const MARK: Record<VerificationCheckStatus, string> = {
  passed: "✓",
  failed: "✗",
  running: "…",
  skipped: "–",
};

const TONE: Record<VerificationCheckStatus, string> = {
  passed: "bg-[#e1f3f0] text-[#0a5e56]",
  failed: "bg-[#fdecec] text-[#b4232a]",
  running: "bg-background text-soft",
  skipped: "bg-background text-faint",
};

/** Whether the change asks for anything of agents. */
export function asksForVerification(verification: ChangeVerificationResponse): boolean {
  const { settings } = verification;
  return settings.tests || settings.agent_reviewers > 0;
}

export function ChangeVerification({ changeId, open }: { changeId: string; open: boolean }) {
  const query = useChangeVerification(changeId, open);
  const verification = query.data;
  if (!verification || !asksForVerification(verification)) return null;
  const { settings, tests, reviews, state, missing, findings } = verification;
  const test = tests.at(-1);
  const approvals = reviews.filter((review) => review.approved).length;
  return (
    <section aria-label="Verification" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-1.5 text-xs">
        <span className="font-semibold">Verification</span>
        <span
          data-state={state}
          className={cn(
            "rounded-full px-2 py-[3px] font-semibold",
            state === "passed" && "bg-[#e1f3f0] text-[#0a5e56]",
            state === "failed" && "bg-[#fdecec] text-[#b4232a]",
            (state === "pending" || state === "blocked") && "bg-background text-soft",
          )}
        >
          {state}
        </span>
        {settings.agent_reviewers > 0 && (
          <span className="text-muted-foreground">
            {approvals} of {settings.quorum} approvals
          </span>
        )}
        {missing.length > 0 && (
          <span className="text-muted-foreground">waiting for {missing.join(", ")}</span>
        )}
      </div>
      {settings.tests && (
        <div className="flex flex-wrap gap-1.5">
          {test === undefined ? (
            <span className="rounded-full bg-background px-2 py-[3px] text-[11px] font-semibold text-soft">
              No test has started
            </span>
          ) : (
            <>
              {test.checks.map((check) => (
                <span
                  key={check.name}
                  title={check.tail || undefined}
                  className={cn(
                    "rounded-full px-2 py-[3px] text-[11px] font-semibold",
                    TONE[check.status],
                  )}
                >
                  {MARK[check.status]} {check.name}
                </span>
              ))}
              <span className="px-1 text-[11px] text-muted-foreground">
                {test.container ? "in a container" : "on the host"}
              </span>
            </>
          )}
        </div>
      )}
      {reviews.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-1 p-0 text-xs">
          {reviews.map((review) => (
            <li key={`${review.reviewer_kind}-${review.reviewer_id}-${review.created_at}`}>
              <span className={review.approved ? "text-[#0a5e56]" : "text-[#b4232a]"}>
                {review.approved ? "✓ approved" : "✗ asked for changes"}
              </span>{" "}
              <span className="text-muted-foreground">by an {review.reviewer_kind}</span>
              {review.findings.length > 0 && (
                <ul className="m-0 ml-4 list-disc text-muted-foreground">
                  {review.findings.map((finding) => (
                    <li key={finding}>{finding}</li>
                  ))}
                </ul>
              )}
            </li>
          ))}
        </ul>
      )}
      {state === "failed" && findings.length > 0 && (
        <p className="m-0 text-xs text-[#b4232a]">{findings.join("; ")}</p>
      )}
    </section>
  );
}
