"use client";

import { useState } from "react";

/** The guided tour: each step opens a screen of the console (a hash route of the demo build) and says what to do there. */
const TOUR = [
  {
    label: "What needs you",
    route: "/",
    hint: "Open the bell in the top bar: a failed task, a blocked one, and changes ready to approve wait there. The tab title counts them too.",
  },
  {
    label: "Switch project",
    route: "/tasks",
    hint: "Open the project switcher in the sidebar and pick marketing-site: the address gains the project, and the lists follow.",
  },
  {
    label: "Make it yours",
    route: "/",
    hint: "In the sidebar choose Edit navigation: pin a page, hide another, move one up. The map keeps it for you.",
  },
  {
    label: "Approve a change",
    route: "/reviews",
    hint: "Open a validated change, read its diff and checks, then approve it. It leaves the inbox.",
  },
  {
    label: "A worker gone quiet",
    route: "/tasks",
    hint: "Create a task. Within a minute the pretend agents run a story: one goes silent, one loses its lease, one has its checks refused, one fails. Watch the bell fill.",
  },
  {
    label: "Insights",
    route: "/insights",
    hint: "Thirty days of made-up figures: success rate, cost, throughput, and the alert that fires.",
  },
  {
    label: "Inventory",
    route: "/inventory",
    hint: "Skills agents receive and guardrails they are held to: approve, assign, simulate.",
  },
];

export function ConsoleFrame({ height = 640 }: { height?: number | string }) {
  const [index, setIndex] = useState(0);
  const [nonce, setNonce] = useState(0);
  const step = TOUR[index] ?? TOUR[0];
  const route = step?.route ?? "/";
  const last = TOUR.length - 1;
  return (
    <div className="frame">
      <div className="chrome" aria-hidden>
        <i />
        <i />
        <i />
        <span>magentos · console · {route}</span>
      </div>
      <div className="tour" role="tablist" aria-label="Guided tour">
        {TOUR.map((item, i) => (
          <button
            key={item.label}
            type="button"
            role="tab"
            aria-selected={i === index}
            className={i === index ? "chip active" : "chip"}
            onClick={() => setIndex(i)}
          >
            {i + 1}. {item.label}
          </button>
        ))}
        <button type="button" className="chip ghost" onClick={() => setNonce(nonce + 1)}>
          Reset demo
        </button>
      </div>
      {step ? (
        <div className="hint">
          <span>
            <strong>
              Step {index + 1} of {TOUR.length}
            </strong>{" "}
            {step.hint}
          </span>
          <span className="steps">
            <button
              type="button"
              className="chip"
              disabled={index === 0}
              onClick={() => setIndex(index - 1)}
            >
              Previous
            </button>
            <button
              type="button"
              className="chip active"
              disabled={index === last}
              onClick={() => setIndex(index + 1)}
            >
              Next
            </button>
          </span>
        </div>
      ) : null}
      <iframe
        key={nonce}
        title="Magentos console, running on fake data"
        src={`/console/demo.html#${route}`}
        style={{ height }}
        loading="lazy"
      />
    </div>
  );
}
