import { describeError } from "@/api/client";
import { useChangeIntegration } from "@/api/queries";
import { Empty } from "@/components/ui/empty";
import { Prop } from "@/components/ui/prop";
import { age, shortSha, shortUuid } from "@/domain/format";
import { approvalCount, type CheckState, checkLabel, checkState } from "@/domain/integration";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";

const MARK: Record<CheckState, { glyph: string; tone: string }> = {
  passed: { glyph: "✓", tone: "text-status-done" },
  failed: { glyph: "✗", tone: "text-destructive" },
  pending: { glyph: "◷", tone: "text-status-validating" },
};

/**
 * Where a change's integration stands: its pull request, the checks the
 * worker observed on the result commit, the verdicts given, and the policy
 * the worker weighs them against.
 */
export function ChangeStanding({ changeId }: { changeId: string }) {
  const now = useNow(30_000);
  const integration = useChangeIntegration(changeId);

  if (integration.isPending) return <Empty>Loading the integration…</Empty>;
  if (integration.isError) {
    return (
      <Empty>
        <span role="alert">
          The integration could not be read: {describeError(integration.error)}
        </span>
      </Empty>
    );
  }

  const data = integration.data;
  const approvals = approvalCount(data);
  const enough = approvals >= data.required_approvals;

  return (
    <div className="flex flex-col gap-3 px-3.5 py-3">
      <div className="flex flex-col gap-0.5">
        <Prop label="Pull request">
          {data.pull_request ? (
            <a href={data.pull_request.url} target="_blank" rel="noreferrer noopener">
              #{data.pull_request.number} into {data.pull_request.target_branch}
            </a>
          ) : (
            <span className="text-muted-foreground">not opened yet: the worker opens it</span>
          )}
        </Prop>
        <Prop label="Approvals" className={enough ? "text-status-done" : "text-status-validating"}>
          {approvals} of {data.required_approvals}
        </Prop>
        <Prop label="Merge" className="text-muted-foreground">
          checks must pass · by {data.merge_method}
        </Prop>
        {data.merge_sha && (
          <Prop label="Merged" mono className="text-status-done">
            as {shortSha(data.merge_sha)}
          </Prop>
        )}
        {!data.merge_sha && data.outcome && (
          <Prop label="Outcome" className="text-destructive">
            {data.outcome}
          </Prop>
        )}
      </div>

      <section aria-label="Checks" className="flex flex-col gap-1">
        <span className="text-[13px] font-semibold">Checks</span>
        {data.checks.length === 0 ? (
          <span className="text-xs text-muted-foreground">no check has reported yet</span>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1 p-0 text-xs">
            {data.checks.map((check) => {
              const state = checkState(check);
              return (
                <li key={check.name} className="flex items-baseline gap-2">
                  <span className={cn("w-3 text-center", MARK[state].tone)} aria-hidden>
                    {MARK[state].glyph}
                  </span>
                  <span className="text-foreground">{check.name}</span>
                  <span className={MARK[state].tone}>{checkLabel(check)}</span>
                  {check.app_slug && <span className="text-faint">{check.app_slug}</span>}
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {data.reviews.length > 0 && (
        <section aria-label="Verdicts" className="flex flex-col gap-1.5">
          <span className="text-[13px] font-semibold">Verdicts</span>
          {data.reviews.map((review) => (
            <div key={`${review.verdict}-${review.created_at}`} className="flex flex-col text-xs">
              <span>
                <span
                  className={
                    review.verdict === "approved" ? "text-status-done" : "text-destructive"
                  }
                >
                  {review.verdict}
                </span>{" "}
                <span className="text-muted-foreground">
                  by {review.user_id ? shortUuid(review.user_id) : "the operator"}{" "}
                  {age(review.created_at, now)} ago
                </span>
              </span>
              {review.note && <span className="text-soft">{review.note}</span>}
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
