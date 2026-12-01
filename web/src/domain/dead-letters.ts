/**
 * Dead letters: outbox deliveries the worker gave up on. What the page shows
 * of each, and where the console can take the operator to see its resource.
 */
import type { DeadLetterResponse } from "@/gen/DeadLetterResponse";
import { changeLabel, shortUuid, taskLabel } from "./format";

/** Where the resource a dead letter concerns opens in the console, if it does. */
export type DeadLetterTarget =
  | { kind: "task"; id: string; label: string }
  | { kind: "change"; id: string; label: string }
  | { kind: "other"; label: string };

export function deadLetterTarget(letter: DeadLetterResponse): DeadLetterTarget {
  switch (letter.aggregate_type) {
    case "task":
      return { kind: "task", id: letter.aggregate_id, label: taskLabel(letter.aggregate_id) };
    case "change":
      return { kind: "change", id: letter.aggregate_id, label: changeLabel(letter.aggregate_id) };
    default:
      return { kind: "other", label: `${letter.aggregate_type} ${shortUuid(letter.aggregate_id)}` };
  }
}

/** A destination without its `io.magentos.` namespace, as the table shows it. */
export function destinationLabel(destination: string): string {
  return destination.startsWith("io.magentos.")
    ? destination.slice("io.magentos.".length)
    : destination;
}

/** How many dead letters each destination holds, the fullest first, then by name. */
export function destinationCounts(
  letters: readonly DeadLetterResponse[],
): { destination: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const letter of letters) {
    counts.set(letter.destination, (counts.get(letter.destination) ?? 0) + 1);
  }
  return [...counts]
    .map(([destination, count]) => ({ destination, count }))
    .sort((a, b) => b.count - a.count || a.destination.localeCompare(b.destination));
}
