/** Time buckets for the overview's charts and sparklines. */

/** The periods the overview offers, and the only `?range=` values the router accepts. */
export const RANGES = [
  { value: "24h", label: "24 h" },
  { value: "14d", label: "14 days" },
  { value: "30d", label: "30 days" },
] as const;

export type Range = (typeof RANGES)[number]["value"];

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

/** The buckets of `range` ending now: hours for a day, days otherwise. */
export function buckets(range: Range, now: number = Date.now()): { start: number; size: number }[] {
  const size = range === "24h" ? HOUR : DAY;
  const count = range === "24h" ? 24 : range === "14d" ? 14 : 30;
  // Align to the bucket boundary in local time, so days start at midnight.
  const end = new Date(now);
  if (size === DAY) end.setHours(24, 0, 0, 0);
  else end.setMinutes(60, 0, 0);
  const last = end.getTime();
  return Array.from({ length: count }, (_, index) => ({
    start: last - (count - index) * size,
    size,
  }));
}

export function since(range: Range, now: number = Date.now()): string {
  const first = buckets(range, now)[0];
  return new Date(first?.start ?? now).toISOString();
}

/** Counts `items` per bucket by the instant `at` gives, keyed by `key`. */
export function countBy<T, K extends string>(
  items: T[],
  at: (item: T) => string,
  key: (item: T) => K | null,
  names: readonly K[],
  range: Range,
  now: number = Date.now(),
): ({ start: number } & Record<K, number>)[] {
  const slots = buckets(range, now);
  const rows = slots.map(
    (slot) =>
      ({
        start: slot.start,
        ...Object.fromEntries(names.map((name) => [name, 0])),
      }) as { start: number } & Record<K, number>,
  );
  const first = slots[0]?.start ?? now;
  const size = slots[0]?.size ?? DAY;
  for (const item of items) {
    const name = key(item);
    if (name === null) continue;
    const index = Math.floor((Date.parse(at(item)) - first) / size);
    const row = rows[index];
    if (!row) continue;
    (row as Record<K, number>)[name] = ((row as Record<K, number>)[name] ?? 0) + 1;
  }
  return rows;
}
