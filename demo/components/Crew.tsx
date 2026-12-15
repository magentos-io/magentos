"use client";

import { useEffect, useState } from "react";
import { AgentCharacter } from "@/components/agent/AgentCharacter";
import type { Phase } from "@/domain/atelier";

/** The console's agent tints, so the crew matches the Atelier. */
export const TINTS = ["#d1246e", "#2f6feb", "#0e8a7e", "#e07a1f", "#7a5af8"];

const CYCLE: [Phase, string][] = [
  ["preparing", "Unpacking the repo"],
  ["harness", "Coding"],
  ["checks", "Running checks"],
  ["publishing", "Proposing a change"],
  ["finished", "Delivered!"],
  ["idle", "Waiting for work"],
];

const NAMES = ["claude-ada", "codex-bea", "cursor-cy"];

/** A row of agents with their hats, each walking through the phases at its own pace. */
export function Crew({ dark = false }: { dark?: boolean }) {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    const id = setInterval(() => setTick((value) => value + 1), 2600);
    return () => clearInterval(id);
  }, []);
  return (
    <div className={dark ? "crew on-dark" : "crew"}>
      {NAMES.map((name, index) => {
        const [phase, label] = CYCLE[(tick + index * 2) % CYCLE.length] ?? CYCLE[0] ?? ["idle", ""];
        return (
          <figure key={name} className="persona" style={{ animationDelay: `${index * 0.35}s` }}>
            <AgentCharacter phase={phase} tint={TINTS[index] ?? TINTS[0] ?? "#d1246e"} size={132} />
            <figcaption>
              <strong>{name}</strong>
              <span style={{ borderColor: TINTS[index] }}>{label}</span>
            </figcaption>
          </figure>
        );
      })}
    </div>
  );
}
