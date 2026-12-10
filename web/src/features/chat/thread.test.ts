import { describe, expect, it } from "vitest";
import type { AttemptMessage } from "@/gen/AttemptMessage";
import type { OutputLine } from "@/gen/OutputLine";
import { buildThread, readLine, withoutMarker, withoutTicket } from "./thread";

const line = (seq: number, at: string, text = `l${seq}`): OutputLine => ({
  seq,
  source: "harness",
  text,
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
const assistant = (...content: unknown[]) =>
  JSON.stringify({ type: "assistant", message: { role: "assistant", content } });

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
    expect(items.map((item) => item.kind)).toEqual(["work", "message", "work"]);
    expect(items[0]?.kind === "work" && items[0].steps).toEqual(["l1", "l2"]);
  });

  it("keeps a message sent after the last line at the end", () => {
    const items = buildThread(
      [line(1, "2026-01-01T10:00:00Z")],
      [message("m", "2026-01-01T11:00:00Z")],
    );
    expect(items.map((item) => item.kind)).toEqual(["work", "message"]);
  });

  it("shows messages alone when nothing was printed", () => {
    expect(buildThread([], [message("a", "2026-01-01T10:00:00Z")])).toHaveLength(1);
  });

  it("reads a stream-json harness as replies with its work folded between them", () => {
    const items = buildThread(
      [
        line(1, "2026-01-01T10:00:00Z", JSON.stringify({ type: "system", subtype: "init" })),
        line(2, "2026-01-01T10:00:01Z", assistant({ type: "text", text: "Looking at the login." })),
        line(
          3,
          "2026-01-01T10:00:02Z",
          assistant({ type: "tool_use", name: "Bash", input: { command: "cargo test" } }),
        ),
        line(4, "2026-01-01T10:00:03Z", JSON.stringify({ type: "user", message: {} })),
        line(
          5,
          "2026-01-01T10:00:04Z",
          assistant({ type: "tool_use", name: "Edit", input: { file_path: "src/login.rs" } }),
        ),
        line(
          6,
          "2026-01-01T10:00:05Z",
          assistant({ type: "text", text: "Postgres or SQLite?\n[waiting for your reply]" }),
        ),
        line(7, "2026-01-01T10:00:06Z", JSON.stringify({ type: "result", result: "Postgres?" })),
      ],
      [],
    );
    expect(items).toMatchObject([
      { kind: "say", text: "Looking at the login.", asks: false },
      { kind: "work", steps: ["Bash · cargo test", "Edit · src/login.rs"] },
      { kind: "say", text: "Postgres or SQLite?", asks: true },
    ]);
  });
});

describe("readLine", () => {
  it("leaves out the runner's copy of a delivered message and keeps its other events", () => {
    const runner = (text: string): OutputLine => ({ seq: 1, source: "runner", text, at: "" });
    expect(readLine(runner("message use Postgres"))).toEqual([]);
    expect(readLine(runner("asking asked a question, waits 300 s at most"))).toEqual([
      { kind: "work", step: "asking asked a question, waits 300 s at most" },
    ]);
  });

  it("hides the runner's task plumbing and the harness's rate-limit notices", () => {
    const runner = (text: string): OutputLine => ({ seq: 1, source: "runner", text, at: "" });
    for (const text of [
      'claimed 16338f48 "hello" e1, lease 299 s',
      "warning ignored in the repository's .magentos.toml, which the host decides: [runner]",
      "harness started",
      "exited with code 0",
      "released 16338f48: the harness committed nothing",
      "kept worktree C:\\cache\\wt",
    ]) {
      expect(readLine(runner(text))).toEqual([]);
    }
    expect(
      readLine(line(1, "", JSON.stringify({ type: "rate_limit_event", rate_limit_info: {} }))),
    ).toEqual([]);
  });

  it("keeps output that only looks like JSON as plain work", () => {
    expect(readLine(line(1, "", "{ not json"))).toEqual([{ kind: "work", step: "{ not json" }]);
  });
});

describe("withoutMarker", () => {
  it("drops the marker only from the last line", () => {
    expect(withoutMarker("Which one?\n[Waiting for your reply]\n")).toEqual({
      text: "Which one?",
      asks: true,
    });
    expect(withoutMarker("I wrote [waiting for your reply] somewhere.")).toEqual({
      text: "I wrote [waiting for your reply] somewhere.",
      asks: false,
    });
  });
});

describe("withoutTicket", () => {
  const ticket = '```magentos-ticket\n{"title": "Retry", "goal": "g"}\n```';

  it("leaves a reply without a ticket as it is", () => {
    expect(withoutTicket("Hello! How can I help?")).toEqual({
      text: "Hello! How can I help?",
      proposes: false,
    });
  });

  it("takes the ticket block out of the reply, closed or still streaming", () => {
    expect(withoutTicket(`I proposed a ticket.\n\n${ticket}`)).toEqual({
      text: "I proposed a ticket.",
      proposes: true,
    });
    expect(withoutTicket('Here:\n```magentos-ticket\n{"title": "Re').text).toBe("Here:");
  });

  it("shows a reply that was only a ticket as a short line", () => {
    const [piece] = readLine(
      line(1, "2026-12-10T10:00:00Z", assistant({ type: "text", text: ticket })),
    );
    expect(piece).toEqual({ kind: "say", text: "I proposed a ticket.", asks: false });
  });
});
