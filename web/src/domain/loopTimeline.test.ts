import { describe, expect, it } from "vitest";
import type { LoopEvent } from "@/gen/LoopEvent";
import type { OutputLine } from "@/gen/OutputLine";
import { loopTimeline } from "./loopTimeline";

function lines(events: LoopEvent[]): OutputLine[] {
  return events.map((event, index) => ({
    seq: index + 1,
    source: "runner",
    text: `@loop ${JSON.stringify(event)}`,
    at: "2026-01-01T00:00:00Z",
  }));
}

describe("loopTimeline", () => {
  it("follows modules, checks, and a wait at a gate", () => {
    const timeline = loopTimeline(
      lines([
        { event: "module_started", module: "work", round: 1 },
        { event: "module_ended", module: "work", ok: true },
        { event: "waiting", module: "verify", reason: "gate" },
      ]),
    );
    expect(timeline.steps).toEqual([{ module: "work", round: 1, state: "ok", checks: [] }]);
    expect(timeline.waiting).toEqual({ module: "verify", reason: "gate" });
  });

  it("clears the wait on resume and counts edits", () => {
    const timeline = loopTimeline(
      lines([
        { event: "waiting", module: "work", reason: "paused" },
        { event: "resumed", module: "work" },
        { event: "loop_changed", revision: 2 },
      ]),
    );
    expect(timeline.waiting).toBeNull();
    expect(timeline.edits).toBe(1);
  });

  it("ignores other lines", () => {
    const other: OutputLine[] = [
      { seq: 1, source: "harness", text: "@loop {}", at: "2026-01-01T00:00:00Z" },
      { seq: 2, source: "runner", text: "@loop not json", at: "2026-01-01T00:00:00Z" },
    ];
    expect(loopTimeline(other).steps).toEqual([]);
  });
});
