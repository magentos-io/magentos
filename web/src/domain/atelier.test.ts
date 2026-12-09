import { describe, expect, it } from "vitest";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AttemptActivity } from "@/gen/AttemptActivity";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { Activity } from "./agents";
import {
  columnOf,
  compact,
  happenings,
  launchCommand,
  modelAccounts,
  phaseLabel,
  phaseOf,
  progressOf,
  slugOf,
  stepIndex,
  summary,
  weekOf,
} from "./atelier";

const NOW = Date.parse("2026-12-09T12:00:00Z");
const DAY = 86_400_000;

const agent = (id: string, extra: Partial<AgentResponse> = {}) =>
  ({ id, name: id, disabled_at: null, harness: null, model: null, ...extra }) as AgentResponse;
const task = (id: string, status: string, attempts = 1) =>
  ({ id, status, attempts, title: `Task ${id}` }) as unknown as TaskListItem;
const change = (id: string, status: string, extra: Partial<ChangeResponse> = {}) =>
  ({
    id,
    status,
    task_id: "t1",
    proposed_by: "a1",
    created_at: new Date(NOW - DAY).toISOString(),
    ...extra,
  }) as unknown as ChangeResponse;
const attempt = (phase: AttemptActivity["phase"]) => ({ phase }) as AttemptActivity;
const working = { kind: "working", task: task("t1", "running") } as Activity;

describe("phaseOf", () => {
  it("puts a disabled agent first, then a stuck lease, then the runner's report", () => {
    expect(
      phaseOf(
        agent("a", { disabled_at: "2026-01-01T00:00:00Z" }),
        working,
        attempt("checks"),
        false,
      ),
    ).toBe("disabled");
    const silent = { kind: "silent", task: task("t1", "running") } as Activity;
    expect(phaseOf(agent("a"), silent, attempt("checks"), false)).toBe("stuck");
    expect(phaseOf(agent("a"), working, attempt("checks"), false)).toBe("checks");
  });

  it("falls back on the lists without a report", () => {
    expect(phaseOf(agent("a"), working, undefined, false)).toBe("harness");
    expect(phaseOf(agent("a"), { kind: "waiting" } as Activity, undefined, false)).toBe("finished");
    expect(phaseOf(agent("a"), { kind: "idle" }, undefined, true)).toBe("draining");
    expect(phaseOf(agent("a"), { kind: "idle" }, undefined, false)).toBe("idle");
  });

  it("says a pause was asked only while the agent works", () => {
    expect(phaseLabel("harness", true)).toBe("Coding · pause requested");
    expect(phaseLabel("idle", true)).toBe("Waiting for a task");
  });
});

describe("stepIndex", () => {
  it("follows the four steps, and stops a stuck agent where it was", () => {
    expect(stepIndex("preparing", undefined)).toBe(0);
    expect(stepIndex("publishing", undefined)).toBe(3);
    expect(stepIndex("finished", undefined)).toBe(4);
    expect(stepIndex("stuck", attempt("checks"))).toBe(2);
    expect(stepIndex("stuck", attempt("finished"))).toBe(3);
    expect(stepIndex("stuck", undefined)).toBe(1);
    expect(stepIndex("idle", undefined)).toBe(-1);
  });
});

describe("progressOf", () => {
  it("counts a level per three integrated changes of the agent", () => {
    const changes = [
      ...["c1", "c2", "c3", "c4"].map((id) => change(id, "integrated")),
      change("c5", "rejected"),
      change("c6", "integrated", { proposed_by: "a2" }),
    ];
    expect(progressOf("a1", changes)).toEqual({
      integrated: 4,
      level: 2,
      percent: 33,
      rank: "Apprentice",
    });
    expect(progressOf("a3", changes).level).toBe(1);
  });
});

describe("weekOf", () => {
  it("counts the week's changes and the open tasks", () => {
    const changes = [
      change("c1", "integrated", { task_id: "t1" }),
      change("c2", "integrated", { task_id: "t2" }),
      change("c3", "stale"),
      change("c4", "proposed"),
      change("old", "integrated", { created_at: new Date(NOW - 8 * DAY).toISOString() }),
    ];
    const tasks = [
      task("t1", "completed", 1),
      task("t2", "completed", 3),
      task("t3", "ready"),
      task("t4", "change_proposed"),
      task("t5", "cancelled"),
    ];
    expect(weekOf(changes, tasks, NOW)).toEqual({
      shipped: 2,
      firstTry: 1,
      ended: 3,
      stale: 1,
      open: 2,
    });
  });
});

describe("columnOf", () => {
  it.each([
    ["ready", "todo"],
    ["failed", "todo"],
    ["running", "doing"],
    ["change_proposed", "review"],
    ["completed", "done"],
    ["cancelled", null],
  ])("puts a %s task in %s", (status, column) => {
    expect(columnOf(task("t", status))).toBe(column);
  });
});

describe("launchCommand", () => {
  const project = { id: "p1", name: "Marketing Site!" };
  it("enrolls two agents and runs them", () => {
    expect(slugOf(project.name)).toBe("marketing-site");
    expect(launchCommand(project, "codex")).toBe(
      [
        "magentos login",
        "magentos agents enroll marketing-site --count 2 --project-id p1 --harness codex",
        "magentos run",
      ].join("\n"),
    );
  });
  it("leaves the run to an MCP harness", () => {
    expect(launchCommand(project, "mcp")).not.toContain("magentos run");
  });
});

describe("happenings", () => {
  const commit = (id: number, operation: string, taskId: string) =>
    ({
      transaction_id: id,
      committed_at: "2026-12-09T11:00:00Z",
      entries: [
        {
          operation,
          table: "tasks",
          record_key: taskId,
          actor_kind: "agent",
          actor: "a1",
          after: null,
        },
      ],
    }) as unknown as ChangeLogCommit;

  it("words the project's claims and reviews, and skips the rest", () => {
    const titles: Record<string, string> = { t1: "Fix login" };
    const out = happenings(
      [
        commit(3, "tasks.renew", "t1"),
        commit(2, "tasks.claim", "t1"),
        commit(1, "changes.approve", "elsewhere"),
      ],
      (id) => titles[id] ?? null,
      () => "bob",
      5,
    );
    expect(out).toEqual([
      { key: 2, agentId: "a1", who: "bob", text: "took “Fix login”", at: "2026-12-09T11:00:00Z" },
    ]);
  });
});

describe("modelAccounts", () => {
  it("groups the enabled agents by harness and model, largest first", () => {
    const accounts = modelAccounts([
      agent("a1", { harness: "codex", model: "gpt" }),
      agent("a2", { harness: "claude-code", model: "opus" }),
      agent("a3", { harness: "claude-code", model: "opus" }),
      agent("a4", { harness: "codex", model: "gpt", disabled_at: "2026-01-01T00:00:00Z" }),
    ]);
    expect(accounts.map((account) => [account.harness, account.agents.length])).toEqual([
      ["claude-code", 2],
      ["codex", 1],
    ]);
  });
});

describe("words", () => {
  it("compacts counts", () => {
    expect(compact(840)).toBe("840");
    expect(compact(48_200)).toBe("48k");
    expect(compact(1_840_000)).toBe("1.8M");
  });
  it("sums the team up", () => {
    expect(summary(0, 0, 0)).toBe(
      "No agent is working, nobody is stuck, no change waits for your review.",
    );
    expect(summary(1, 2, 3)).toBe(
      "1 agent is working, 2 need you, 3 changes wait for your review.",
    );
  });
});
