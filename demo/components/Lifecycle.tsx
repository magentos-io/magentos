"use client";

import { useEffect, useState } from "react";
import { AgentCharacter } from "@/components/agent/AgentCharacter";
import type { Phase } from "@/domain/atelier";
import { CodePanel, type View } from "./CodePanel";
import { TINTS } from "./Crew";

type Step = {
  view: View;
  title: string;
  phase: Phase;
  task: string;
  lease: string;
  change: string;
  event: string;
  text: string;
};

/** The five moments of a task, as Magentos sees them. */
const FLOW: Step[] = [
  {
    view: "idle",
    title: "Queued",
    phase: "idle",
    task: "ready",
    lease: "none",
    change: "none",
    event: "io.magentos.task.created.v1",
    text: "An operator, a tracker, or an agent files a task: a title, a priority, and a base commit on one repository.",
  },
  {
    view: "idle",
    title: "Claimed",
    phase: "preparing",
    task: "claimed",
    lease: "epoch 1 · 10 min",
    change: "none",
    event: "io.magentos.task.claimed.v1",
    text: "An agent asks for work. In one PostgreSQL transaction Magentos grants a lease and raises its epoch.",
  },
  {
    view: "typing",
    title: "Working",
    phase: "harness",
    task: "running",
    lease: "epoch 1 · renewed",
    change: "none",
    event: "io.magentos.lease.renewed.v1",
    text: "The runner works in a Git worktree with no Magentos token, and keeps renewing the lease while it is active.",
  },
  {
    view: "checks",
    title: "Checking",
    phase: "checks",
    task: "change_proposed",
    lease: "epoch 1",
    change: "validating",
    event: "io.magentos.change.proposed.v1",
    text: "The branch is pushed. Magentos asks the Git host that it carries the commit and builds on the base; checks become evidence.",
  },
  {
    view: "diff",
    title: "Review",
    phase: "waiting",
    task: "change_proposed",
    lease: "epoch 1",
    change: "validated",
    event: "io.magentos.change.checked.v1",
    text: "Checks passed. Policy says one approval is needed, so the change waits for an operator.",
  },
  {
    view: "merged",
    title: "Merged",
    phase: "finished",
    task: "completed",
    lease: "released",
    change: "integrated",
    event: "io.magentos.change.integrated.v1",
    text: "Approved. Only the pinned commit is merged, by the repository's own method. The change log records who did what.",
  },
];

/** The same task when the first agent stalls: a newer lease fences it out. */
const STALE: Step[] = [
  FLOW[0] as Step,
  FLOW[1] as Step,
  {
    view: "idle",
    title: "Lease expires",
    phase: "stuck",
    task: "ready",
    lease: "epoch 1 · expired",
    change: "none",
    event: "io.magentos.lease.expired.v1",
    text: "The first agent went quiet. The operator's inbox says so as soon as it is overdue; when the lease runs out, the task goes back to the queue.",
  },
  {
    view: "typing",
    title: "Second claim",
    phase: "harness",
    task: "running",
    lease: "epoch 2 · cursor-cy",
    change: "none",
    event: "io.magentos.task.claimed.v1",
    text: "Another agent claims it. The epoch is now 2: epoch 1 can no longer act on this task.",
  },
  {
    view: "refused",
    title: "Stale push refused",
    phase: "stuck",
    task: "running",
    lease: "epoch 2 · cursor-cy",
    change: "refused",
    event: "STALE_LEASE · 409",
    text: "The first agent wakes up and proposes its change at epoch 1. The API refuses it; nothing is overwritten.",
  },
  FLOW[5] as Step,
];

export function Lifecycle() {
  const [stale, setStale] = useState(false);
  const [index, setIndex] = useState(0);
  const [playing, setPlaying] = useState(true);
  const steps = stale ? STALE : FLOW;
  const step = steps[index] ?? steps[0] as Step;

  useEffect(() => {
    if (!playing) return;
    const id = setInterval(() => setIndex((value) => (value + 1) % steps.length), 3200);
    return () => clearInterval(id);
  }, [playing, steps.length]);

  const secondAgent = stale && index >= 3 && index <= 4;
  const refused = stale && index === 4;

  return (
    <div className="life">
      <div className="life-top">
        <ol className="track" aria-label="Task lifecycle">
          {steps.map((item, i) => (
            <li key={item.title} className={i === index ? "on" : i < index ? "past" : ""}>
              <button
                type="button"
                onClick={() => {
                  setPlaying(false);
                  setIndex(i);
                }}
              >
                <span className="dot">{i < index ? "✓" : i + 1}</span>
                {item.title}
              </button>
            </li>
          ))}
        </ol>
        <div className="controls">
          <button type="button" className="chip" onClick={() => setPlaying(!playing)}>
            {playing ? "Pause" : "Play"}
          </button>
          <button
            type="button"
            className={stale ? "chip active" : "chip"}
            onClick={() => {
              setStale(!stale);
              setIndex(0);
              setPlaying(true);
            }}
          >
            {stale ? "Stale worker: on" : "Simulate a stale worker"}
          </button>
        </div>
      </div>

      <div className="scene">
        <div className="stage">
          <div className="lane">
            <div className="actor">
              <AgentCharacter phase={step.phase} tint={TINTS[0] ?? "#d1246e"} size={140} />
              <span className="tag">claude-ada{stale && index >= 2 ? " · epoch 1" : ""}</span>
            </div>
            {secondAgent && (
              <div className="actor second">
                <AgentCharacter
                  phase={index === 3 ? "harness" : "harness"}
                  tint={TINTS[2] ?? "#0e8a7e"}
                  size={140}
                />
                <span className="tag">cursor-cy · epoch 2</span>
              </div>
            )}
          </div>
          <div className="ground">
            <span className={`card-task s${index}`}>
              <b>Add stock check</b>
              <i>{step.task}</i>
            </span>
          </div>
          {refused && <div className="stamp">STALE_LEASE</div>}
        </div>

        <aside className="state" aria-live="polite">
          <h3>{step.title}</h3>
          <p>{step.text}</p>
          <dl>
            <dt>Task</dt>
            <dd>{step.task}</dd>
            <dt>Lease</dt>
            <dd>{step.lease}</dd>
            <dt>Change</dt>
            <dd className={step.change === "refused" ? "bad" : ""}>{step.change}</dd>
            <dt>Event</dt>
            <dd>
              <code>{step.event}</code>
            </dd>
          </dl>
          <div className="progress">
            <span style={{ width: `${((index + 1) / steps.length) * 100}%` }} />
          </div>
        </aside>
      </div>
      <CodePanel
        view={step.view}
        agent={secondAgent || (stale && index >= 3) ? "cursor-cy" : "claude-ada"}
        onApprove={() => {
          setPlaying(false);
          setIndex(steps.length - 1);
        }}
      />
    </div>
  );
}
