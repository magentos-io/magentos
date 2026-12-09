/** How the console names placement: requirements, costs, hosts, and offers. */

import type { PlacementCost } from "@/gen/PlacementCost";
import type { PlacementStrategy } from "@/gen/PlacementStrategy";
import type { RunnerHostAvailability } from "@/gen/RunnerHostAvailability";
import type { RunnerOffer } from "@/gen/RunnerOffer";

const REQUIRES = "io.magentos.task.requires.";
const LEGACY = "requires.";

/** `capacity.memory` for `io.magentos.task.requires.capacity.memory`; a
 * former `requires.gpu` reads as the label it now is. */
export function requirementName(key: string): string {
  if (key.startsWith(REQUIRES)) return key.slice(REQUIRES.length);
  if (key.startsWith(LEGACY)) return `label.${key.slice(LEGACY.length)}`;
  return key;
}

const TERMS: [keyof PlacementCost, string][] = [
  ["start_delay", "wait"],
  ["cold_start", "cold start"],
  ["failure", "failure"],
  ["load", "load"],
  ["cost", "price"],
  ["rules", "rules"],
];

/** The sum of a cost's terms, in minutes. */
export function costTotal(cost: PlacementCost): number {
  return TERMS.reduce((sum, [term]) => sum + cost[term], 0);
}

/** `12.5 min`, to one decimal. */
export function minutes(value: number): string {
  return `${(Math.round(value * 10) / 10).toFixed(1)} min`;
}

/** The terms that count, as `wait 3.0 min`, largest first. */
export function costTerms(cost: PlacementCost): string[] {
  return TERMS.filter(([term]) => Math.abs(cost[term]) >= 0.05)
    .sort(([a], [b]) => Math.abs(cost[b]) - Math.abs(cost[a]))
    .map(([term, label]) => `${label} ${minutes(cost[term])}`);
}

/** The planner's presets, in the order the Capacity screen offers them. */
export const STRATEGIES: readonly { id: PlacementStrategy; label: string; text: string }[] = [
  {
    id: "fastest-start",
    label: "Fastest start",
    text: "The machine that can start the task soonest.",
  },
  {
    id: "affinity",
    label: "Affinity",
    text: "Where the repository is already cloned: less time lost preparing.",
  },
  { id: "pack", label: "Pack", text: "Fill one machine before calling on another." },
  { id: "spread", label: "Spread", text: "Spread the load over every machine." },
  {
    id: "balanced",
    label: "Balanced",
    text: "A compromise between start delay, load, and repositories already cloned.",
  },
];

export const strategyLabel = (id: PlacementStrategy) =>
  STRATEGIES.find((strategy) => strategy.id === id)?.label ?? id;

/** `2 of 3 busy`, or `no fresh report`. */
export function slotSummary(availability: RunnerHostAvailability | null): string {
  if (!availability) return "no fresh report";
  const busy = availability.slots.filter((slot) => slot.task_id).length;
  return `${busy} of ${availability.slots.length} busy`;
}

/** What a host accepts, briefly: `any task` when it sets no limit. */
export function offerSummary(offer: RunnerOffer): string {
  const parts: string[] = [];
  if (offer.repositories && offer.repositories.length > 0) {
    parts.push(
      `${offer.repositories.length} repositor${offer.repositories.length === 1 ? "y" : "ies"}`,
    );
  }
  if (offer.min_priority !== undefined && offer.min_priority !== null) {
    parts.push(`priority ≥ ${offer.min_priority}`);
  }
  if (offer.warm_only) parts.push("warm only");
  if (offer.max_wait_seconds !== undefined && offer.max_wait_seconds !== null) {
    parts.push(`waits ≤ ${offer.max_wait_seconds}s`);
  }
  return parts.length > 0 ? parts.join(" · ") : "any task";
}
