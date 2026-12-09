import { clock, countdown } from "@/domain/format";
import { leaseSpans } from "@/domain/leases";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import { useWorkspace } from "@/workspace/context";

/** Each epoch of the task's lease on one time axis: renewals are the gaps,
 * the dashed tail is the TTL left, and violet marks proposals. */
export function LeaseTimeline({
  entries,
  lease,
  changes,
  now,
}: {
  entries: ChangeLogEntry[];
  lease: LeaseResponse | null;
  changes: ChangeResponse[];
  now: number;
}) {
  const { agentName } = useWorkspace();
  const spans = leaseSpans(entries);
  if (spans.length === 0) {
    return <p className="m-0 px-3.5 py-3 text-xs text-muted-foreground">Never claimed.</p>;
  }
  const start = spans[0]?.start ?? now;
  const end = Math.max(now, ...spans.map((span) => span.end));
  const width = Math.max(1, end - start);
  const x = (at: number) => `${(((at - start) / width) * 100).toFixed(2)}%`;
  const w = (from: number, to: number) =>
    `${Math.max(0.6, ((to - from) / width) * 100).toFixed(2)}%`;
  const current = lease && new Date(lease.expires_at).getTime() > now ? lease.epoch : null;

  return (
    <div className="flex flex-col gap-2.5 px-3.5 pt-3.5 pb-3">
      {spans.map((span) => {
        const live = span.epoch === current;
        const until = live ? now : span.end;
        return (
          <div key={span.epoch} className="grid grid-cols-[42px_1fr] items-center gap-2">
            <span className="font-mono text-xs text-muted-foreground">ep {span.epoch}</span>
            <div className="relative h-[18px] rounded bg-surface-2">
              <span
                className="absolute top-[3px] h-3 rounded-[3px]"
                style={{
                  left: x(span.start),
                  width: w(span.start, until),
                  background: live ? "var(--chart-1)" : "var(--chart-2)",
                }}
              />
              {live && (
                <span
                  className="absolute top-[3px] box-border h-3 rounded-[3px] border border-dashed border-chart-1"
                  style={{ left: x(now), width: w(now, span.end) }}
                />
              )}
              {span.renewals.map((at) => (
                <span
                  key={at}
                  className="absolute top-0 h-[18px] w-0.5 bg-card"
                  style={{ left: x(at) }}
                />
              ))}
              <span
                className="absolute top-px truncate font-mono text-[11px] text-soft"
                style={{ left: `calc(${x(span.start)} + 4px)` }}
              >
                {agentName(span.holderId)} · {span.renewals.length} renewals
              </span>
            </div>
          </div>
        );
      })}
      <div className="relative ml-[50px] h-3.5">
        {changes.map((change) => {
          const at = Date.parse(change.created_at);
          if (at < start) return null;
          return (
            <span
              key={change.id}
              title={`proposed ${clock(change.created_at)}`}
              className="absolute -top-10 h-[46px] w-0.5 bg-status-proposed"
              style={{ left: x(at) }}
            />
          );
        })}
        <span className="absolute top-1 left-0 font-mono text-[11px] text-faint">
          {clock(new Date(start))}
        </span>
        <span className="absolute top-1 right-0 font-mono text-[11px] text-faint">
          {clock(new Date(end))}
        </span>
      </div>
      <p className="m-0 text-xs text-muted-foreground">
        Gaps are renewals.{" "}
        {current !== null && lease
          ? `Dashed: ${countdown(lease.expires_at, now)} left. A call with an older epoch fails with STALE_LEASE.`
          : "No lease is held now."}
      </p>
    </div>
  );
}
