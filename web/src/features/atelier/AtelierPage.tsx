/**
 * The Atelier, the console's home: who works on what right now, each agent
 * as a character, what waits on you, and what just happened.
 */
import { Link, useNavigate } from "@tanstack/react-router";
import { AlertTriangle, Check } from "lucide-react";
import { type ReactNode, useMemo } from "react";
import { useAlerts } from "@/api/analytics";
import { useLive } from "@/api/live";
import { useWaiting } from "@/api/waiting";
import { AgentCharacter, tintOf } from "@/components/agent/AgentCharacter";
import { PhaseChip, StepBar, XpBar } from "@/components/agent/parts";
import { type AgentView, useAtelier } from "@/components/atelier/AtelierProvider";
import { AgentCommandButton } from "@/components/operations/AgentCommandButton";
import { CARD, H2, PAGE } from "@/components/ui/layout";
import { happenings, isWorking, summary, tokens, weekOf } from "@/domain/atelier";
import { needsYou } from "@/domain/attention";
import { age } from "@/domain/format";
import { AGENT_DRAIN } from "@/gen/ops";
import { AGENT_MANAGE, LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

export function AtelierPage() {
  const { views, openChanges, tasks, changes, now, openAgent } = useAtelier();
  const navigate = useNavigate();
  const working = views.filter((view) => isWorking(view.phase)).length;
  const stuck = views.filter((view) => view.phase === "stuck");
  const week = weekOf(changes, tasks, now);
  const helped = stuck[0];

  const help = (view: AgentView) => {
    if (view.attempt) void navigate({ to: "/chat", search: { task: view.attempt.task_id } });
    else openAgent(view.agent.id);
  };

  return (
    <div className={PAGE}>
      <section className="flex flex-wrap items-stretch gap-4">
        <div className="flex flex-[999_1_420px] flex-col gap-2.5 rounded-2xl bg-ink p-6 text-white">
          <span className="text-xs font-semibold tracking-[0.08em] text-[#f7a8c8] uppercase">
            Live
          </span>
          <p className="m-0 font-display text-[22px] leading-[1.35] font-semibold">
            {summary(working, stuck.length, openChanges.length)}
          </p>
          <div className="mt-1.5 flex flex-wrap gap-2">
            {helped && (
              <button
                type="button"
                onClick={() => help(helped)}
                className="min-h-10 cursor-pointer rounded-full border-0 bg-primary px-3.5 font-[inherit] text-[13px] font-semibold text-white"
              >
                Help {helped.agent.name}
              </button>
            )}
            {openChanges.length > 0 && (
              <Link
                to="/reviews"
                className="flex min-h-10 items-center rounded-full border border-[#3a3e4a] px-3.5 text-[13px] font-semibold text-white no-underline hover:text-white"
              >
                Review {openChanges.length} change{openChanges.length === 1 ? "" : "s"}
              </Link>
            )}
          </div>
        </div>
        <div className={`${CARD} flex flex-[1_1_260px] flex-col gap-3 p-5`}>
          <span className="text-[13px] font-semibold">The team this week</span>
          <div className="flex gap-5">
            <Figure value={String(week.shipped)} label="changes integrated" />
            <Figure
              value={week.ended ? `${Math.round((week.shipped / week.ended) * 100)} %` : "—"}
              label="of decided changes"
            />
          </div>
          <div className="flex flex-wrap gap-1.5">
            {week.firstTry > 0 && (
              <span className="rounded-full bg-accent px-2 py-1 text-[11px] font-semibold text-accent-foreground">
                First try ×{week.firstTry}
              </span>
            )}
            {week.ended > 0 && week.stale === 0 && (
              <span className="rounded-full bg-[#e1f3f0] px-2 py-1 text-[11px] font-semibold text-[#0a5e56]">
                No stale change
              </span>
            )}
            {week.ended === 0 && (
              <span className="text-xs text-muted-foreground">
                Nothing decided in the last 7 days yet.
              </span>
            )}
          </div>
        </div>
      </section>

      <section className="flex flex-wrap items-start gap-6">
        <div className="flex min-w-0 flex-[999_1_520px] flex-col gap-3.5">
          <div className="flex flex-wrap items-baseline gap-2.5">
            <h2 className={H2}>The atelier</h2>
            <span className="text-[13px] text-muted-foreground">
              Click an agent to follow it and talk to it
            </span>
          </div>
          {views.length === 0 ? (
            <NoAgents />
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3.5">
              {views.map((view) => (
                <AgentCard key={view.agent.id} view={view} />
              ))}
            </div>
          )}
        </div>
        <div className="flex min-w-0 flex-[1_1_280px] flex-col gap-3.5">
          <YourMove />
          <JustHappened />
        </div>
      </section>
    </div>
  );
}

function Figure({ value, label }: { value: string; label: string }) {
  return (
    <div className="flex flex-col">
      <span className="font-display text-[28px] leading-none font-bold">{value}</span>
      <span className="text-xs text-muted-foreground">{label}</span>
    </div>
  );
}

function NoAgents() {
  const { can, projectId } = useWorkspace();
  return (
    <div className={`${CARD} flex flex-col items-center gap-3 px-6 py-10 text-center`}>
      <AgentCharacter phase="idle" tint="#d1246e" size={96} />
      <p className="m-0 max-w-[420px] text-sm text-muted-foreground">
        {projectId
          ? "No agent works in this project yet. Enroll one, start its runner, and it appears here."
          : "Pick or create a project in the switcher to see its agents."}
      </p>
      {projectId && can(AGENT_MANAGE) && (
        <Link
          to="/agents"
          search={{ enroll: true }}
          className="flex min-h-10 items-center rounded-[10px] bg-ink px-4 text-[13px] font-semibold text-white no-underline hover:text-white"
        >
          Enroll an agent
        </Link>
      )}
    </div>
  );
}

function AgentCard({ view }: { view: AgentView }) {
  const { offers } = useWorkspace();
  const { openAgent } = useAtelier();
  const navigate = useNavigate();
  const { agent, attempt, progress } = view;
  const used = attempt ? attempt.input_tokens + attempt.output_tokens : 0;
  const meta = [
    attempt && `Round ${attempt.round + 1}`,
    used > 0 && `${tokens(used)} tokens`,
    agent.model,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <article className="flex flex-col overflow-hidden rounded-2xl border border-border bg-card transition-[box-shadow,transform] duration-200 hover:-translate-y-0.5 hover:shadow-[0_8px_24px_rgba(20,22,27,0.08)]">
      <button
        type="button"
        onClick={() => openAgent(agent.id)}
        aria-label={`Follow ${agent.name}`}
        className="relative flex h-[150px] cursor-pointer items-end justify-center border-0 p-0 pb-1.5"
        style={{ background: view.soft }}
      >
        <span className="absolute top-3 left-3 rounded-full bg-white px-2 py-[5px] text-[11px] leading-none font-bold text-foreground">
          Lv. {progress.level}
        </span>
        <PhaseChip
          phase={view.phase}
          label={view.label}
          tint={view.tint}
          soft={view.soft}
          onScene
          className="absolute top-3 right-3 max-w-[60%] truncate"
        />
        <AgentCharacter phase={view.phase} tint={view.tint} size={118} />
      </button>
      <div className="flex flex-col gap-2.5 px-4 pt-3.5 pb-4">
        <div className="flex items-baseline justify-between gap-2">
          <span className="truncate font-display text-base leading-[1.2] font-semibold">
            {agent.name}
          </span>
          <span className="text-[11px] whitespace-nowrap text-faint">{progress.rank}</span>
        </div>
        <span className="min-h-9 text-[13px] leading-[1.4] text-soft">
          {view.task?.title ?? (agent.disabled_at ? "Disabled" : "No task")}
        </span>
        <StepBar step={view.step} phase={view.phase} tint={view.tint} />
        {meta && <span className="truncate text-xs text-muted-foreground">{meta}</span>}
        <XpBar progress={progress} tint={view.tint} />
        <div className="flex gap-2">
          <button
            type="button"
            onClick={() =>
              void navigate({
                to: "/chat",
                search: attempt ? { task: attempt.task_id } : { agent: agent.id },
              })
            }
            className="min-h-10 flex-1 cursor-pointer rounded-[10px] border border-border bg-surface px-3 font-[inherit] text-[13px] font-semibold text-foreground hover:bg-surface-2"
          >
            Talk
          </button>
          {offers(AGENT_DRAIN) && !agent.disabled_at && (
            <AgentCommandButton agent={agent.id} name={agent.name} draining={view.draining} large />
          )}
        </div>
      </div>
    </article>
  );
}

const MOVE_ROW =
  "flex w-full cursor-pointer gap-3 border-0 border-b border-border bg-transparent px-4 py-3.5 text-left font-[inherit] text-foreground no-underline last:border-b-0 hover:bg-surface-2 hover:text-foreground";

/** What waits on the operator, grouped: who needs help, what to review, what failed, which alerts fire. */
function YourMove() {
  const { tasks, changes, now, view, openAgent } = useAtelier();
  const { agentName } = useWorkspace();
  const navigate = useNavigate();
  const waiting = useWaiting(now);
  const alerts = useAlerts();
  const needs = useMemo(
    () => needsYou(tasks, changes, now, waiting),
    [tasks, changes, now, waiting],
  );

  const help = needs.filter((need) => need.kind === "stuck" || need.kind === "silent").slice(0, 3);
  const review = needs.filter((need) => need.kind === "approve" || need.kind === "review");
  const ready = review.filter((need) => need.kind === "approve").length;
  const failed = needs.filter((need) => need.kind === "failed" || need.kind === "blocked");
  const firing = (alerts.data?.rules ?? []).filter((rule) => rule.state.firing);

  const rows = help.length + (review.length ? 1 : 0) + (failed.length ? 1 : 0) + firing.length;
  return (
    <>
      <h2 className={H2}>Your move</h2>
      <div className={`${CARD} flex flex-col overflow-hidden`}>
        {rows === 0 && (
          <p className="m-0 px-4 py-5 text-[13px] text-muted-foreground">
            Nothing waits on you. The agents carry on.
          </p>
        )}
        {help.map((need) => {
          const holder = need.lease?.holder_id ?? null;
          const agent = holder ? view(holder) : undefined;
          return (
            <button
              key={`${need.kind}-${need.taskId}`}
              type="button"
              className={MOVE_ROW}
              onClick={() => {
                if (agent?.attempt) {
                  void navigate({ to: "/chat", search: { task: agent.attempt.task_id } });
                } else if (holder) openAgent(holder);
              }}
            >
              <Badge tone="bg-[#fdecec] text-[#b4232a]">!</Badge>
              <span className="flex flex-col gap-0.5">
                <span className="text-[13px] font-semibold">
                  {agentName(holder)} {need.kind === "stuck" ? "lost its lease" : "went silent"}
                </span>
                <span className="text-xs leading-[1.4] text-muted-foreground">
                  On “{need.title}” for {age(new Date(need.since), now)}. Send it a word or take the
                  task back.
                </span>
              </span>
            </button>
          );
        })}
        {review.length > 0 && (
          <Link to="/reviews" className={MOVE_ROW}>
            <Badge tone="bg-[#e6eefd] text-[#1d4fb8]">
              <Check className="size-4" strokeWidth={2.6} aria-hidden />
            </Badge>
            <span className="flex flex-col gap-0.5">
              <span className="text-[13px] font-semibold">
                {review.length} change{review.length === 1 ? "" : "s"} to review
              </span>
              <span className="text-xs leading-[1.4] text-muted-foreground">
                {ready === review.length
                  ? "Checks green on all. Approve to integrate."
                  : `${ready} with green checks, ready to approve.`}
              </span>
            </span>
          </Link>
        )}
        {failed.length > 0 && (
          <Link to="/tasks" search={{ status: "attention" }} className={MOVE_ROW}>
            <Badge tone="bg-[#fff4db] text-[#8a5a00]">
              <AlertTriangle className="size-4" aria-hidden />
            </Badge>
            <span className="flex flex-col gap-0.5">
              <span className="text-[13px] font-semibold">
                {failed.length} task{failed.length === 1 ? "" : "s"} failed or blocked
              </span>
              <span className="text-xs leading-[1.4] text-muted-foreground">
                Requeue them, or unblock what they wait on.
              </span>
            </span>
          </Link>
        )}
        {firing.map((rule) => (
          <Link key={rule.name} to="/insights" className={MOVE_ROW}>
            <Badge tone="bg-[#fff4db] text-[#8a5a00]">
              <AlertTriangle className="size-4" aria-hidden />
            </Badge>
            <span className="flex flex-col gap-0.5">
              <span className="text-[13px] font-semibold">Alert: {rule.name}</span>
              <span className="text-xs leading-[1.4] text-muted-foreground">
                {rule.description}
              </span>
            </span>
          </Link>
        ))}
      </div>
    </>
  );
}

function Badge({ tone, children }: { tone: string; children: ReactNode }) {
  return (
    <span
      aria-hidden
      className={`flex size-8 flex-none items-center justify-center rounded-[9px] text-[15px] font-extrabold ${tone}`}
    >
      {children}
    </span>
  );
}

function JustHappened() {
  const { can, agentName } = useWorkspace();
  const { tasks, now } = useAtelier();
  const live = useLive();
  const titles = useMemo(() => new Map(tasks.map((task) => [task.id, task.title])), [tasks]);
  if (!can(LOG_READ)) return null;
  const items = happenings(
    live.commits,
    (id) => titles.get(id) ?? null,
    (entry) =>
      entry.actor_kind === "agent"
        ? agentName(entry.actor)
        : entry.actor_kind === "worker"
          ? "Magentos"
          : "You",
    5,
  );
  return (
    <>
      <h2 className={`${H2} mt-2`}>Just happened</h2>
      {items.length === 0 ? (
        <p className="m-0 text-[13px] text-muted-foreground">
          Waiting for the next claim or proposal…
        </p>
      ) : (
        <ol className="m-0 flex list-none flex-col gap-3 p-0 text-[13px] leading-[1.4]">
          {items.map((item) => (
            <li key={item.key} className="flex gap-2.5">
              <span
                aria-hidden
                className="mt-1.5 size-2 flex-none rounded-full"
                style={{ background: item.agentId ? tintOf(item.agentId) : "#8a8f9c" }}
              />
              <span>
                <b>{item.who}</b> {item.text}{" "}
                <span className="text-faint">· {age(item.at, now)} ago</span>
              </span>
            </li>
          ))}
        </ol>
      )}
    </>
  );
}
