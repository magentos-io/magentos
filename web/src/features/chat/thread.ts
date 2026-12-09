/** A conversation with an agent, from what it printed and what was sent to it. */
import type { AttemptMessage } from "@/gen/AttemptMessage";
import type { OutputLine } from "@/gen/OutputLine";

export type ThreadItem =
  | { kind: "message"; key: string; at: string; message: AttemptMessage }
  | { kind: "output"; key: string; at: string; lines: OutputLine[] };

/** Output lines in blocks, with each message at the moment it was sent. */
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
    const last = items[items.length - 1];
    if (last?.kind === "output") last.lines.push(line);
    else items.push({ kind: "output", key: `out-${line.seq}`, at: line.at, lines: [line] });
  }
  flushMessagesBefore(null);
  return items;
}
