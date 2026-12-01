import { describe, expect, it } from "vitest";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { AGENT, TASK } from "@/testing/change-log";
import { activityLine, activityOf, heldBy, tokenSummary } from "./agents";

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

describe("tokenSummary", () => {
  const key = (expires: string | null, revoked: string | null = null) =>
    ({ id: "k", expires_at: expires, revoked_at: revoked }) as AgentTokenResponse;

  it("counts the tokens that still work and names the soonest expiry", () => {
    expect(tokenSummary(undefined, now)).toBe("Reading tokens…");
    expect(tokenSummary([], now)).toBe("No working token");
    expect(tokenSummary([key(at(-10)), key(at(3600), at(-1))], now)).toBe("No working token");
    expect(tokenSummary([key(at(6 * 3600))], now)).toBe("1 token · expires in 6h");
    expect(tokenSummary([key(at(7200)), key(at(600))], now)).toBe("2 tokens · next expires in 10m");
    expect(tokenSummary([key(null), key(at(600))], now)).toBe("2 tokens · one never expires");
  });
});

describe("activityLine", () => {
  it("says what the agent holds, waits on, or that it waits for work", () => {
    expect(activityLine(activityOf(agent, [held("running", 240, 60)], [], now), now)).toBe(
      "Working on “t” · 4m of lease left",
    );
    expect(activityLine({ kind: "idle" }, now)).toMatch(/^Idle/);
    expect(activityLine(activityOf(agent, [held("claimed", -120, 420)], [], now), now)).toBe(
      "Lease on “t” expired 2m ago",
    );
  });
});
