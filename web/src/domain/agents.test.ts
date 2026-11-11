import { describe, expect, it } from "vitest";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { AGENT, TASK } from "@/testing/change-log";
import { activityOf, heldBy } from "./agents";

const now = Date.parse("2026-11-11T13:00:00Z");
const at = (seconds: number) => new Date(now + seconds * 1000).toISOString();

const agent = { id: AGENT, name: "codex-1", disabled_at: null } as AgentResponse;

function held(status: string, expiresIn: number, renewedAgo: number, by = AGENT): TaskListItem {
  return {
    id: TASK,
    title: "t",
    status,
    lease: {
      holder_id: by,
      epoch: 1,
      expires_at: at(expiresIn),
      holder_harness: null,
      holder_model: null,
      renewed_at: at(-renewedAgo),
    },
  } as TaskListItem;
}

const openChange = (by: string) =>
  ({ id: "c1", task_id: TASK, proposed_by: by, status: "validated" }) as ChangeResponse;

describe("activityOf", () => {
  it("reads a holder as working, silent, or lapsed by its lease", () => {
    expect(activityOf(agent, [held("running", 240, 60)], [], now).kind).toBe("working");
    // Granted 300 s, renewed 240 s ago: it should have renewed 100 s before expiry.
    expect(activityOf(agent, [held("claimed", 60, 240)], [], now).kind).toBe("silent");
    expect(activityOf(agent, [held("claimed", -5, 305)], [], now).kind).toBe("lapsed");
  });

  it("is disabled whatever else it holds", () => {
    const off = { ...agent, disabled_at: at(-60) };

    expect(activityOf(off, [held("running", 240, 60)], [], now)).toEqual({
      kind: "disabled",
      since: now - 60_000,
    });
  });

  it("is waiting when its change awaits review, and idle with nothing at all", () => {
    expect(activityOf(agent, [], [openChange(AGENT)], now).kind).toBe("waiting");
    expect(activityOf(agent, [], [openChange("someone-else")], now).kind).toBe("idle");
  });

  it("ignores a lease it no longer holds", () => {
    // A released task keeps its lease row but is ready again.
    expect(heldBy(agent, [held("ready", -600, 900)])).toBeNull();
    expect(heldBy(agent, [held("running", 240, 60, "someone-else")])).toBeNull();
  });
});
