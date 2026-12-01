import { describe, expect, it } from "vitest";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import { entry, lease, TASK } from "@/testing/change-log";
import { entriesOf, invalidationsFor } from "./live";

describe("invalidationsFor", () => {
  it("marks the task list and the touched task stale on a lease change", () => {
    const commit: ChangeLogCommit = {
      position: 7,
      transaction_id: 10,
      committed_at: "2026-11-11T13:00:00Z",
      entries: [lease(1, "2026-11-11T13:00:00Z", 2, "2026-11-11T13:05:00Z")],
    };

    expect(invalidationsFor(commit)).toEqual([["tasks"], ["task", TASK], ["logs", "resource"]]);
  });

  it("marks a change and its integration stale when a check or a review is recorded", () => {
    const change = "0f3c1a2b-0000-4000-8000-000000000003";
    for (const table of ["change_checks", "change_reviews", "change_integrations"]) {
      const commit: ChangeLogCommit = {
        position: 12,
        transaction_id: 14,
        committed_at: "2026-11-11T13:00:00Z",
        entries: [entry({ table, resources: [change, TASK] })],
      };

      const keys = invalidationsFor(commit);

      expect(keys, table).toContainEqual(["changes"]);
      // The prefix of the change's detail and its integration.
      expect(keys, table).toContainEqual(["change", change]);
    }
  });

  it("marks every secret listing stale when a secret changes", () => {
    const commit: ChangeLogCommit = {
      position: 9,
      transaction_id: 12,
      committed_at: "2026-11-24T10:00:00Z",
      entries: [entry({ table: "secrets", resources: [] })],
    };

    expect(invalidationsFor(commit)).toEqual([["secrets"], ["logs", "resource"]]);
  });

  it("marks groups and their members stale when a membership or a user changes", () => {
    const commit: ChangeLogCommit = {
      position: 10,
      transaction_id: 13,
      committed_at: "2026-11-25T10:00:00Z",
      entries: [
        entry({ table: "group_members", resources: [] }),
        entry({ table: "users", resources: [] }),
      ],
    };

    expect(invalidationsFor(commit)).toEqual([["groups"], ["logs", "resource"], ["users"]]);
  });

  it("lists each key once for a transaction of many rows", () => {
    const commit: ChangeLogCommit = {
      position: 8,
      transaction_id: 11,
      committed_at: "2026-11-11T13:00:00Z",
      entries: [
        entry({ table: "tasks" }),
        entry({ id: 2, table: "tasks" }),
        entry({ id: 3, table: "tags" }),
      ],
    };

    const keys = invalidationsFor(commit).map((key) => JSON.stringify(key));

    expect(new Set(keys).size).toBe(keys.length);
    expect(keys).toContain(JSON.stringify(["tags"]));
  });

  it("orders streamed entries newest first", () => {
    const commits: ChangeLogCommit[] = [
      {
        position: 9,
        transaction_id: 2,
        committed_at: "",
        entries: [entry({ id: 3 }), entry({ id: 4 })],
      },
      { position: 8, transaction_id: 1, committed_at: "", entries: [entry({ id: 1 })] },
    ];

    expect(entriesOf(commits).map((item) => item.id)).toEqual([4, 3, 1]);
  });
});
