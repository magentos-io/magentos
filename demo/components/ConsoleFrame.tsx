"use client";

import { useState } from "react";

/** Screens of the console worth a guided look, as hash routes of the demo build. */
const TOUR = [
  { label: "Atelier", route: "/", hint: "What needs you, at a glance." },
  { label: "Tasks", route: "/tasks", hint: "Create a task; a fake agent claims it within seconds." },
  { label: "Reviews", route: "/reviews", hint: "Approve or reject a proposed change." },
  { label: "Graph", route: "/graph", hint: "Tasks, leases, and changes as a graph." },
  { label: "Change log", route: "/log", hint: "Every write, attributed. Watch it fill." },
  {
    label: "Inventory",
    route: "/inventory",
    hint: "Skills agents receive and guardrails they are held to: approve, assign, simulate.",
  },
  { label: "Agents", route: "/agents", hint: "The agents enrolled in the project." },
  { label: "Capacity", route: "/capacity", hint: "Model accounts, placement, and machines, under Agents." },
  { label: "Roles", route: "/access", hint: "Who holds which role, and why, under Members." },
];

export function ConsoleFrame({ height = 640 }: { height?: number | string }) {
  const [route, setRoute] = useState("/");
  const [nonce, setNonce] = useState(0);
  const step = TOUR.find((item) => item.route === route);
  return (
    <div className="frame">
      <div className="chrome" aria-hidden>
        <i />
        <i />
        <i />
        <span>magentos · console · {route}</span>
      </div>
      <div className="tour" role="tablist" aria-label="Guided tour">
        {TOUR.map((item) => (
          <button
            key={item.route}
            type="button"
            role="tab"
            aria-selected={item.route === route}
            className={item.route === route ? "chip active" : "chip"}
            onClick={() => setRoute(item.route)}
          >
            {item.label}
          </button>
        ))}
        <button type="button" className="chip ghost" onClick={() => setNonce(nonce + 1)}>
          Reset demo
        </button>
      </div>
      {step ? <p className="hint">{step.hint}</p> : null}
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
