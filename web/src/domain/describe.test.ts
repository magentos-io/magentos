import { describe, expect, it } from "vitest";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import { entry, lease, TASK } from "@/testing/change-log";
import { describeCommit, summarizeEntry } from "./describe";
import { shortId } from "./format";

describe("descriptions", () => {
  it("summarize an update by the fields it moved, without version noise", () => {
    const text = summarizeEntry(
      entry({
        delta: {
          status: { before: "ready", after: "claimed" },
          version: { before: 1, after: 2 },
        },
      }),
    );

    expect(text).toBe("status ready → claimed");
  });

  it("name a commit after its command", () => {
    const commit: ChangeLogCommit = {
      position: 1,
      transaction_id: 1,
      committed_at: "2026-11-11T13:00:00Z",
      entries: [
        entry({ operation: "tasks.claim" }),
        lease(2, "2026-11-11T13:00:00Z", 3, "2026-11-11T13:05:00Z"),
      ],
    };

    const line = describeCommit(commit, () => "claude-code-1");

    expect(line.text).toBe(`Task claimed · ${shortId("TSK", TASK)} ep 3`);
    expect(line.actor).toBe("tasks.claim · claude-code-1");
  });
});
