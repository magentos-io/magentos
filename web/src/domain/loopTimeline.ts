/**
 * An attempt's loop as a timeline, read back from the typed lines its runner
 * writes into the output (`LoopEvent` in the contracts: a `runner` line that
 * starts with `@loop ` and holds JSON).
 */
import type { LoopEvent } from "@/gen/LoopEvent";
import type { OutputLine } from "@/gen/OutputLine";

const PREFIX = "@loop ";

export type StepState = "running" | "ok" | "failed" | "waiting";

export type TimelineStep = {
  module: string;
  round: number;
  state: StepState;
  /** Why it waits: `paused` or `gate`. */
  reason?: string;
  checks: { name: string; passed: boolean }[];
};

export type Timeline = {
  steps: TimelineStep[];
  /** Times the attempt took an edited loop in. */
  edits: number;
  /** The loop the attempt runs and why, once it said. */
  selected: { name: string; revision: number; reasons: string[] } | null;
  /** What the attempt waits for now, if it waits. */
  waiting: { module: string; reason: string } | null;
};

/** The event a line reports, if it reports one. */
export function parseLoopEvent(text: string): LoopEvent | null {
  if (!text.startsWith(PREFIX)) return null;
  try {
    return JSON.parse(text.slice(PREFIX.length)) as LoopEvent;
  } catch {
    return null;
  }
}

/** The timeline of the lines, oldest first. */
export function loopTimeline(lines: OutputLine[]): Timeline {
  const steps: TimelineStep[] = [];
  let edits = 0;
  let waiting: Timeline["waiting"] = null;
  let selected: Timeline["selected"] = null;
  const last = (module: string) => [...steps].reverse().find((step) => step.module === module);
  for (const line of lines) {
    if (line.source !== "runner") continue;
    const event = parseLoopEvent(line.text);
    if (!event) continue;
    switch (event.event) {
      case "loop_selected":
        selected = { name: event.name, revision: event.revision, reasons: event.reasons };
        break;
      case "module_started":
        steps.push({ module: event.module, round: event.round, state: "running", checks: [] });
        break;
      case "module_ended": {
        const step = last(event.module);
        if (step) step.state = event.ok ? "ok" : "failed";
        break;
      }
      case "check_result": {
        const step = [...steps].reverse().find((candidate) => candidate.state === "running");
        (step ?? steps[steps.length - 1])?.checks.push({
          name: event.name,
          passed: event.passed,
        });
        break;
      }
      case "waiting":
        waiting = { module: event.module, reason: event.reason };
        break;
      case "resumed":
        waiting = null;
        break;
      case "loop_changed":
        edits += 1;
        break;
    }
  }
  return { steps, edits, selected, waiting };
}
