import { describe, expect, it } from "vitest";
import type { AttemptMessage } from "@/gen/AttemptMessage";
import type { OutputLine } from "@/gen/OutputLine";
import { buildThread } from "./thread";

const line = (seq: number, at: string): OutputLine => ({
  seq,
  source: "harness",
  text: `l${seq}`,
  at,
});
const message = (id: string, at: string): AttemptMessage => ({
  id,
  task_id: "t",
  lease_epoch: 1,
  author_id: null,
  body: id,
  created_at: at,
  state: "queued",
});

describe("buildThread", () => {
  it("puts a message between the output lines around it", () => {
    const items = buildThread(
      [
        line(1, "2026-01-01T10:00:00Z"),
        line(2, "2026-01-01T10:00:01Z"),
        line(3, "2026-01-01T10:05:00Z"),
      ],
      [message("m", "2026-01-01T10:02:00Z")],
    );
    expect(items.map((item) => item.kind)).toEqual(["output", "message", "output"]);
    expect(items[0]?.kind === "output" && items[0].lines).toHaveLength(2);
  });

  it("keeps a message sent after the last line at the end", () => {
    const items = buildThread(
      [line(1, "2026-01-01T10:00:00Z")],
      [message("m", "2026-01-01T11:00:00Z")],
    );
    expect(items.map((item) => item.kind)).toEqual(["output", "message"]);
  });

  it("shows messages alone when nothing was printed", () => {
    expect(buildThread([], [message("a", "2026-01-01T10:00:00Z")])).toHaveLength(1);
  });
});
