import { describe, expect, it } from "vitest";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { AGENT, TASK } from "@/testing/change-log";
import { needsYou, renewBefore, waitKey } from "./attention";

const now = Date.parse("2026-11-11T13:00:00Z");
const at = (seconds: number) => new Date(now + seconds * 1000).toISOString();

function lease(expiresIn: number, renewedAgo: number | null, epoch = 2): LeaseResponse {
  return {
    holder_id: AGENT,
    epoch,
    expires_at: at(expiresIn),
    holder_harness: null,
    holder_model: null,
    renewed_at: renewedAgo === null ? null : at(-renewedAgo),
  };
}

let count = 0;
function task(
  title: string,
  status: string,
  held: LeaseResponse | null = null,
  createdAgo = 3600,
): TaskListItem {
  count += 1;
  return {
    id: `${TASK.slice(0, 30)}${String(count).padStart(6, "0")}`,
    mrn: `mrn:io.magentos:task:${count}`,
    repository_id: TASK,
    title,
    base_sha: "a".repeat(40),
    description: "",
    priority: 0,
    status,
    version: 1,
    created_at: at(-createdAgo),
    attempts: 1,
    max_attempts: 3,
    lease: held,
  } as TaskListItem;
}

function change(of: TaskListItem, status: string, createdAgo = 600): ChangeResponse {
  count += 1;
  return {
    id: `${TASK.slice(0, 30)}${String(count).padStart(6, "0")}`,
    task_id: of.id,
    proposed_by: AGENT,
    lease_epoch: 1,
    agent_harness: null,
    agent_model: null,
    base_sha: "a".repeat(40),
    result_sha: "b".repeat(40),
    branch: "magentos/x",
    status,
    version: 1,
    created_at: at(-createdAgo),
  } as ChangeResponse;
}

describe("renewBefore", () => {
  it("is the last third of the duration granted at the last call", () => {
    // Granted 300 s, so the holder should renew 100 s before expiry.
    expect(renewBefore(lease(60, 240))).toBe(now + 60_000 - 100_000);
  });

  it("is unknown without a renewal time", () => {
    expect(renewBefore(lease(60, null))).toBeNull();
  });
});

describe("needsYou", () => {
  it("puts stuck leases first, then silent holders, approvals, and failures", () => {
    const stuck = task("stuck", "claimed", lease(-30, 330));
    const working = task("working", "running", lease(240, 60));
    const silent = task("silent", "claimed", lease(60, 240));
    const failed = task("failed", "failed");
    const blocked = task("blocked", "blocked");
    const ready = task("ready", "ready", lease(-600, 900));
    const tasks = [working, failed, blocked, stuck, silent, ready];

    const needs = needsYou(tasks, [change(working, "validated")], now);

    expect(needs.map((need) => [need.title, need.kind])).toEqual([
      ["stuck", "stuck"],
      ["silent", "silent"],
      ["working", "approve"],
      ["failed", "failed"],
      ["blocked", "blocked"],
    ]);
  });

  it("does not list a task that is not leased, however old its lease", () => {
    expect(needsYou([task("ready", "ready", lease(-600, 900))], [], now)).toEqual([]);
  });

  it("lists a change under review as a review until its checks pass", () => {
    const proposed = task("proposed", "change_proposed");
    const needs = needsYou(
      [proposed],
      [change(proposed, "validating"), change(proposed, "integrated")],
      now,
    );

    expect(needs.map((need) => need.kind)).toEqual(["review"]);
    expect(needs[0]?.changeStatus).toBe("validating");
  });

  it("names a change's task by its short ID when the task is not listed", () => {
    const unlisted = task("unlisted", "change_proposed");
    const needs = needsYou([], [change(unlisted, "validated")], now);

    expect(needs[0]?.title).toMatch(/^TSK-/);
    expect(needs[0]?.task).toBeNull();
  });

  it("lists the oldest first within a kind", () => {
    const older = task("older", "failed", null, 7200);
    const newer = task("newer", "failed", null, 60);

    expect(needsYou([newer, older], [], now).map((need) => need.title)).toEqual(["older", "newer"]);
  });

  it("leaves out a silent lease the operator chose to wait for, until it is stuck", () => {
    const silent = task("silent", "claimed", lease(60, 240, 2));
    const waiting = new Set([waitKey(silent.id, 2)]);

    expect(needsYou([silent], [], now, waiting)).toEqual([]);
    // A later epoch is another lease: the choice does not carry over.
    const reclaimed = { ...silent, lease: lease(60, 240, 3) };
    expect(needsYou([reclaimed], [], now, waiting)).toHaveLength(1);
    // Once it lapses it is stuck, and listed whatever was chosen.
    const lapsed = { ...silent, lease: lease(-5, 305, 2) };
    expect(needsYou([lapsed], [], now, waiting).map((need) => need.kind)).toEqual(["stuck"]);
  });
});
