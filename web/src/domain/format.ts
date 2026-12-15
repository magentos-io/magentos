/** Short labels the console shows for long identifiers and instants. */

/** `TSK-7F3A` for a task, `CHG-0B41` for a change: the first four hex digits.
 * Screens keep the full ID in a tooltip and in what they copy. */
export function shortId(prefix: "TSK" | "CHG" | "AGT" | "REPO", id: string): string {
  return `${prefix}-${id.replace(/-/g, "").slice(0, 4).toUpperCase()}`;
}

export const taskLabel = (id: string) => shortId("TSK", id);
export const changeLabel = (id: string) => shortId("CHG", id);

/** The first seven characters of a Git object ID, as Git abbreviates it. */
export function shortSha(sha: string): string {
  return sha.slice(0, 7);
}

/** `45s`, `32m`, `3h`, `2d`: how long ago `at` was. */
export function age(at: string | Date, now: number = Date.now()): string {
  const seconds = Math.max(0, Math.round((now - new Date(at).getTime()) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/** `08:04` left, or `1:02:30` for more than an hour; `00:00` once past. */
export function countdown(until: string | Date, now: number = Date.now()): string {
  const total = Math.max(0, Math.floor((new Date(until).getTime() - now) / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  const pad = (value: number) => value.toString().padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${pad(minutes)}:${pad(seconds)}`;
}

/** `14:03:02` in the viewer's time zone. */
export function clock(at: string | Date): string {
  return new Date(at).toLocaleTimeString(undefined, {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

/** `6 Nov`. */
export function day(at: string | Date): string {
  return new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** `2026-11-11 14:03:02` in the viewer's time zone. */
export function dateTime(at: string | Date): string {
  const date = new Date(at);
  return `${date.toLocaleDateString("sv-SE")} ${clock(date)}`;
}

/** `0f3c…` for a UUID inside dense tables. */
export function shortUuid(id: string): string {
  return `${id.slice(0, 8)}…`;
}

/** A span of seconds in the unit that reads best: seconds, minutes, or hours. */
export function duration(seconds: number): string {
  if (seconds < 90) return `${Math.round(seconds)} s`;
  if (seconds < 5400) return `${Math.round(seconds / 60)} min`;
  return `${(seconds / 3600).toFixed(1)} h`;
}
