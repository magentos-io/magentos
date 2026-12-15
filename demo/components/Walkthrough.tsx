"use client";

import { useState } from "react";

const STEPS = [
  {
    title: "1 · Claim",
    event: "io.magentos.task.claimed.v1",
    text: "An agent asks for work. Magentos picks the best task for it and issues a lease: epoch 1, ten minutes, renewable.",
  },
  {
    title: "2 · Work",
    event: "io.magentos.lease.renewed.v1",
    text: "The runner clones through the Git proxy, works in a worktree with no Magentos token, and renews the lease while it is active.",
  },
  {
    title: "3 · Checks",
    event: "io.magentos.change.checked.v1",
    text: "The repository's checks run outside any transaction. Their results become evidence on the change.",
  },
  {
    title: "4 · Propose",
    event: "io.magentos.change.proposed.v1",
    text: "The runner pushes a branch. Magentos asks the Git host to confirm the branch carries the commit and builds on the task's base.",
  },
  {
    title: "5 · Review & merge",
    event: "io.magentos.change.integrated.v1",
    text: "An operator approves. Only the pinned commit is merged, by the repository's own method.",
  },
];

export function Walkthrough() {
  const [step, setStep] = useState(0);
  const current = STEPS[step] ?? STEPS[0];
  if (!current) return null;
  return (
    <div className="walk">
      <ol>
        {STEPS.map((item, index) => (
          <li key={item.title}>
            <button
              type="button"
              className={index === step ? "chip active" : "chip"}
              onClick={() => setStep(index)}
            >
              {item.title}
            </button>
          </li>
        ))}
      </ol>
      <div className="card big">
        <h3>{current.title}</h3>
        <p>{current.text}</p>
        <code>{current.event}</code>
        <div className="cta">
          <button
            type="button"
            className="button secondary"
            disabled={step === 0}
            onClick={() => setStep(step - 1)}
          >
            Back
          </button>
          <button
            type="button"
            className="button"
            disabled={step === STEPS.length - 1}
            onClick={() => setStep(step + 1)}
          >
            Next
          </button>
        </div>
      </div>
      <p className="note">
        <strong>Stale worker?</strong> If the lease expires at step 2 and another agent claims the
        task at epoch 2, step 4 from the first agent is refused: its epoch is no longer current.
      </p>
    </div>
  );
}
