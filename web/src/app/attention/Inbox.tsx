import { Link } from "@tanstack/react-router";
import { Bell } from "lucide-react";
import { useState } from "react";
import { waitForLease } from "@/api/waiting";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { MessageBox } from "@/components/operations/MessageBox";
import { ReviewChangeDialog, type Verdict } from "@/components/operations/ReviewChangeDialog";
import { Button } from "@/components/ui/button";
import { SidePanel } from "@/components/ui/dialog";
import { type Need, needHeadline } from "@/domain/attention";
import { age } from "@/domain/format";
import { CHANGE_APPROVE, CHANGE_REJECT } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";
import { canNotify, enableNotifications, setNotify, useNotifyPref } from "./notify-pref";
import { useAttention } from "./use-attention";

/**
 * What waits on you, from any page: a bell with the count, and a sheet to
 * answer in place (write to an agent, wait for it, approve or reject a change),
 * with no trip to the agent's own page.
 */
export function Inbox() {
  const needs = useAttention();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        variant="outline"
        size="icon"
        aria-label={needs.length ? `${needs.length} need you` : "Nothing needs you"}
        onClick={() => setOpen(true)}
        className="relative h-11 w-11"
      >
        <Bell aria-hidden />
        {needs.length > 0 && (
          <span className="absolute -top-1.5 -right-1.5 min-w-5 rounded-full bg-primary px-1.5 py-1 text-center text-[11px] leading-none font-bold text-white">
            {needs.length > 99 ? "99+" : needs.length}
          </span>
        )}
      </Button>
      <SidePanel
        open={open}
        onOpenChange={setOpen}
        title="Needs you"
        description="Answer here, wherever you are in the console."
      >
        {needs.length === 0 && (
          <p className="m-0 text-[13px] text-muted-foreground">
            Nothing waits on you. The agents carry on.
          </p>
        )}
        {needs.map((need) => (
          <NeedRow key={`${need.kind}-${need.changeId ?? need.taskId}`} need={need} />
        ))}
        <NotifyToggle />
      </SidePanel>
    </>
  );
}

function NeedRow({ need }: { need: Need }) {
  const { agentName, offers } = useWorkspace();
  const { changes, now } = useAtelier();
  const [verdict, setVerdict] = useState<Verdict | null>(null);
  const holder = need.lease?.holder_id ?? null;
  const who = holder ? agentName(holder) : undefined;
  const change = need.changeId ? changes.find((one) => one.id === need.changeId) : undefined;

  return (
    <article className="flex flex-col gap-2.5 rounded-xl border border-border bg-surface p-3.5">
      <header className="flex flex-col gap-0.5">
        <span className="text-[13px] font-semibold">{needHeadline(need, who)}</span>
        <span className="text-xs text-muted-foreground">for {age(new Date(need.since), now)}</span>
      </header>

      {need.kind === "silent" && need.lease && (
        <>
          <MessageBox
            task={need.taskId}
            epoch={need.lease.epoch}
            agentName={who ?? "the agent"}
            quick={["Are you still working on this?", "Please summarise where you are."]}
          />
          <div>
            <Button
              variant="outline"
              size="sm"
              onClick={() =>
                need.lease &&
                waitForLease(need.taskId, need.lease.epoch, Date.parse(need.lease.expires_at))
              }
            >
              Wait for it
            </Button>
          </div>
        </>
      )}

      {(need.kind === "approve" || need.kind === "review") && change && (
        <>
          <div className="flex flex-wrap gap-2">
            {offers(CHANGE_APPROVE) && (
              <Button variant="primary" size="sm" onClick={() => setVerdict("approve")}>
                Approve
              </Button>
            )}
            {offers(CHANGE_REJECT) && (
              <Button variant="outline" size="sm" onClick={() => setVerdict("reject")}>
                Reject
              </Button>
            )}
            <Button asChild variant="ghost" size="sm">
              <Link to="/reviews">Open review</Link>
            </Button>
          </div>
          {verdict && (
            <ReviewChangeDialog
              change={change}
              verdict={verdict}
              open
              onOpenChange={(next) => !next && setVerdict(null)}
            />
          )}
        </>
      )}

      {(need.kind === "stuck" || need.kind === "failed" || need.kind === "blocked") && (
        <div>
          <Button asChild variant="outline" size="sm">
            <Link to="/tasks/$taskId" params={{ taskId: need.taskId }}>
              Open the task
            </Link>
          </Button>
        </div>
      )}
    </article>
  );
}

function NotifyToggle() {
  const on = useNotifyPref();
  if (!canNotify()) return null;
  return (
    <label className="flex items-center gap-2 text-xs text-soft">
      <input
        type="checkbox"
        checked={on}
        onChange={(event) => {
          if (event.target.checked) void enableNotifications();
          else setNotify(false);
        }}
      />
      Notify me when this tab is hidden
    </label>
  );
}
