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
