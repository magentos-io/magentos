/**
 * A conversation with an agent, from what it printed and what was sent to it.
 *
 * A harness that speaks Claude Code's `stream-json` prints one JSON object a
 * line: its words become the agent's replies, its tool calls the work shown
 * folded between them. Any other output is work too, line by line, so a
 * harness that prints plain text still reads, only without replies.
 */
import type { AttemptMessage } from "@/gen/AttemptMessage";
import type { OutputLine } from "@/gen/OutputLine";

/** The line a model ends its reply with when it waits for an answer; the runner's `ASK_MARKER`. */
export const ASK_MARKER = "[waiting for your reply]";

/** The info string of the block in which a discussion's agent proposes a ticket; the runner's `TICKET_FENCE`. */
export const TICKET_FENCE = "magentos-ticket";

/** `text` without its ticket blocks, which the thread shows as proposals, and whether it had one. */
export function withoutTicket(text: string): { text: string; proposes: boolean } {
  // An unclosed block runs to the end: the reply may still be streaming.
  const block = /```magentos-ticket[^\n]*\n[\s\S]*?(```|$)/g;
  const stripped = text.replace(block, "");
  return { text: stripped.trim(), proposes: stripped !== text };
}

export type ThreadItem =
  /** What you sent. */
  | { kind: "message"; key: string; at: string; message: AttemptMessage }
  /** What the agent said. */
  | { kind: "say"; key: string; at: string; text: string; asks: boolean }
  /** What it did meanwhile: tool calls, the runner's events, plain output. */
  | { kind: "work"; key: string; at: string; steps: string[] };

/** What one output line adds to the thread. */
type Piece = { kind: "say"; text: string; asks: boolean } | { kind: "work"; step: string };

const LONGEST_STEP = 160;

/** The runner's events that only narrate the task's mechanics. */
const PLUMBING = /^(claimed |harness started|exited |released |kept worktree |warning ignored in )/;

const cut = (text: string) =>
  text.length > LONGEST_STEP ? `${text.slice(0, LONGEST_STEP - 1)}…` : text;

/** `text` without the marker line, and whether it had one. */
export function withoutMarker(text: string): { text: string; asks: boolean } {
  const lines = text.trimEnd().split("\n");
  const last = lines.at(-1)?.trim().toLowerCase();
  if (last !== ASK_MARKER) return { text: text.trim(), asks: false };
  return { text: lines.slice(0, -1).join("\n").trim(), asks: true };
}

/** One line naming a tool call: the tool, then what it acts on. */
function toolStep(name: string, input: unknown): string {
  const fields = (input ?? {}) as Record<string, unknown>;
  const subject = ["command", "file_path", "path", "pattern", "url", "description", "query"]
    .map((field) => fields[field])
    .find((value): value is string => typeof value === "string" && value.trim() !== "");
  return cut(subject ? `${name} · ${subject.replaceAll("\n", " ")}` : name);
}

/** What a `stream-json` object adds, or null when it adds nothing worth showing. */
function fromJson(value: Record<string, unknown>): Piece[] | null {
  switch (value.type) {
    case "assistant": {
      const message = value.message as { content?: unknown } | undefined;
      const blocks = Array.isArray(message?.content) ? message.content : [];
      return blocks.flatMap((block: Record<string, unknown>): Piece[] => {
        if (block.type === "text" && typeof block.text === "string" && block.text.trim()) {
          const { text: said, asks } = withoutMarker(block.text);
          const { text, proposes } = withoutTicket(said);
          if (proposes) return [{ kind: "say", text: text || "I proposed a ticket.", asks }];
          return text || asks ? [{ kind: "say", text, asks }] : [];
        }
        if (block.type === "tool_use" && typeof block.name === "string") {
          return [{ kind: "work", step: toolStep(block.name, block.input) }];
        }
        return [];
      });
    }
    // Tool results, the session's start, and the turn's summary, which
    // repeats the last reply: the calls and the replies already tell it.
    // A rate-limit notice is the harness's bookkeeping, not work.
    case "user":
    case "system":
    case "result":
    case "stream_event":
    case "rate_limit_event":
      return [];
    default:
      return null;
  }
}

/** What `line` adds to the thread. */
export function readLine(line: OutputLine): Piece[] {
  const text = line.text.trim();
  if (!text) return [];
  if (line.source === "runner") {
    // The runner repeats each message it delivered; the thread shows it as sent.
    if (text.startsWith("message ")) return [];
    // Its task plumbing (claim, start, exit, release, worktree) is the run's
    // business, not the conversation's.
    if (PLUMBING.test(text)) return [];
    return [{ kind: "work", step: cut(text) }];
  }
  if (line.source === "harness" && text.startsWith("{")) {
    try {
      const value: unknown = JSON.parse(text);
      if (value && typeof value === "object") {
        const pieces = fromJson(value as Record<string, unknown>);
        if (pieces) return pieces;
      }
    } catch {
      // Not JSON after all: plain output.
    }
  }
  return [{ kind: "work", step: cut(text) }];
}

/** The output read as replies and folded work, with each message at the moment it was sent. */
export function buildThread(lines: OutputLine[], messages: AttemptMessage[]): ThreadItem[] {
  const sent = [...messages].sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at));
  const items: ThreadItem[] = [];
  let next = 0;
  const flushMessagesBefore = (at: string | null) => {
    while (next < sent.length) {
      const message = sent[next];
      if (!message || (at !== null && Date.parse(message.created_at) > Date.parse(at))) return;
      items.push({ kind: "message", key: message.id, at: message.created_at, message });
      next += 1;
    }
  };
  for (const line of lines) {
    flushMessagesBefore(line.at);
    for (const [index, piece] of readLine(line).entries()) {
      const key = `out-${line.seq}-${index}`;
      const last = items[items.length - 1];
      if (piece.kind === "say") {
        items.push({ kind: "say", key, at: line.at, text: piece.text, asks: piece.asks });
      } else if (last?.kind === "work") {
        last.steps.push(piece.step);
      } else {
        items.push({ kind: "work", key, at: line.at, steps: [piece.step] });
      }
    }
  }
  flushMessagesBefore(null);
  return items;
}
