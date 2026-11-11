/**
 * Idempotency keys for the console's mutations.
 *
 * A key names one intent of the user, such as one click on "Release lease".
 * It is made when the user commits the intent and reused as-is on every retry
 * of that intent, so a retry after a lost answer cannot act twice.
 */

/** A random UUID v4. `crypto.randomUUID` exists only on secure origins, and a
 * console reached over plain HTTP on a LAN address is not one. */
export function uuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x40;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/** A fresh key for one attempt of `operationId` from the web console, such as
 * `web-io.magentos.task.release-<uuid>`, the shape the CLI and TUI use. */
export function newIdempotencyKey(operationId: string): string {
  return `web-${operationId}-${uuid()}`;
}
