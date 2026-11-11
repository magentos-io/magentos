/**
 * Silent leases the operator chose to let lapse.
 *
 * "Wait" tells the console to stop listing a silent agent under "Needs you"
 * until its lease runs out. It is the operator's note to themselves, kept in
 * this browser only: the API knows nothing of it, and another operator, or
 * another browser, still sees the agent as silent. Each choice names a lease
 * by task and epoch and carries the instant that lease lapses, so it
 * disappears by itself and never hides a later lease.
 */
import { useMemo, useSyncExternalStore } from "react";
import { waitKey } from "@/domain/attention";

const KEY = "magentos.waiting";

type Entry = { task: string; epoch: number; until: number };

let entries: Entry[] | null = null;
const listeners = new Set<() => void>();

function parse(raw: string | null): Entry[] {
  try {
    const value: unknown = raw === null ? [] : JSON.parse(raw);
    if (!Array.isArray(value)) return [];
    return value.filter(
      (item): item is Entry =>
        typeof item === "object" &&
        item !== null &&
        typeof item.task === "string" &&
        Number.isFinite(item.epoch) &&
        Number.isFinite(item.until),
    );
  } catch {
    return [];
  }
}

function load(): Entry[] {
  if (entries === null) {
    try {
      entries = parse(localStorage.getItem(KEY));
    } catch {
      // Storage blocked: the choices live as long as the page.
      entries = [];
    }
  }
  return entries;
}

function save(next: Entry[]) {
  entries = next;
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {
    // Storage blocked: see `load`.
  }
  for (const listener of listeners) listener();
}

/** The choices still in force at `now`, as `waitKey`s. */
export function currentWaits(now: number): Set<string> {
  return new Set(
    load()
      .filter((entry) => entry.until > now)
      .map((entry) => waitKey(entry.task, entry.epoch)),
  );
}

/** Stops listing lease `epoch` of `task` until it lapses at `until`. */
export function waitForLease(task: string, epoch: number, until: number, now = Date.now()) {
  const kept = load().filter(
    (entry) => entry.until > now && !(entry.task === task && entry.epoch === epoch),
  );
  save([...kept, { task, epoch, until }]);
}

/** Lists lease `epoch` of `task` again. */
export function stopWaiting(task: string, epoch: number) {
  save(load().filter((entry) => !(entry.task === task && entry.epoch === epoch)));
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  // Another tab changed the choices.
  const onStorage = (event: StorageEvent) => {
    if (event.key !== KEY) return;
    entries = null;
    listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** The leases being waited for at `now`. */
export function useWaiting(now: number): ReadonlySet<string> {
  const stored = useSyncExternalStore(subscribe, load);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `stored` is what changes
  return useMemo(() => currentWaits(now), [stored, now]);
}
