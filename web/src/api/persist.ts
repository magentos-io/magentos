/**
 * The query cache kept across reloads, so a reload paints what the screen last
 * showed and then refreshes it, instead of starting empty.
 *
 * Rules, since the browser's disk is not the API:
 * - Only lists a signed-in person could already read are written, chosen here
 *   by query key and nowhere else (`mayPersist`): never tokens, secrets,
 *   attempt output, the shell, diffs or file contents.
 * - One store per user and API origin (`cacheKeyFor`), so another account
 *   never sees it, and it goes at sign-out (`clearPersistedCaches`).
 * - A new build or a stale day drops it (`BUILD_ID`, `MAX_AGE_MS`).
 */
import type { PersistedClient, Persister } from "@tanstack/react-query-persist-client";
import { del, get, keys, set } from "idb-keyval";

declare const __BUILD_ID__: string | undefined;

/** Changes with every build: a deploy, or a contract change, starts the cache afresh. */
export const BUILD_ID = typeof __BUILD_ID__ === "string" ? __BUILD_ID__ : "dev";
export const MAX_AGE_MS = 24 * 60 * 60 * 1000;
const PREFIX = "magentos.cache.";

/** The second part of a list's key names something that is not a project's list. */
const NOT_A_PROJECT_LIST = new Set(["tokens", "drains", "runner-hosts", "task"]);
const PROJECT_LISTS = new Set(["tasks", "changes", "agents", "repositories"]);
const WHOLE = new Set(["me", "projects", "organizations"]);

/**
 * Whether the answer to `queryKey` may be written to the browser's disk: the
 * caller, the projects, the organizations, and the lists of one project.
 */
export function mayPersist(queryKey: readonly unknown[]): boolean {
  const [head, second] = queryKey;
  if (typeof head !== "string") return false;
  if (WHOLE.has(head)) return queryKey.length === 1;
  return (
    PROJECT_LISTS.has(head) &&
    queryKey.length === 2 &&
    typeof second === "string" &&
    !NOT_A_PROJECT_LIST.has(second)
  );
}

/** The user an access token (a JWT) names, or null for anything else. */
export function userOf(token: string | null): string | null {
  const payload = token?.split(".")[1];
  if (!payload) return null;
  try {
    const padded = payload.replace(/-/g, "+").replace(/_/g, "/");
    const claims = JSON.parse(atob(padded.padEnd(Math.ceil(padded.length / 4) * 4, "="))) as {
      sub?: unknown;
    };
    return typeof claims.sub === "string" && claims.sub ? claims.sub : null;
  } catch {
    return null;
  }
}

/** Where one user's cache lives, on one API origin. */
export function cacheKeyFor(user: string, origin: string): string {
  return `${PREFIX}${origin}.${user}`;
}

/** Writes the cache to IndexedDB, at most once a second: it is async and big. */
export function createIdbPersister(key: string, throttleMs = 1000): Persister {
  let latest: PersistedClient | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  return {
    persistClient: (client) => {
      latest = client;
      if (timer !== null) return;
      timer = setTimeout(() => {
        timer = null;
        if (latest) void set(key, latest).catch(() => undefined);
      }, throttleMs);
    },
    restoreClient: async () => {
      try {
        return await get<PersistedClient>(key);
      } catch {
        return undefined;
      }
    },
    removeClient: async () => {
      latest = null;
      await del(key).catch(() => undefined);
    },
  };
}

/** Forgets every user's cache, at sign-out. */
export async function clearPersistedCaches(): Promise<void> {
  try {
    const all = await keys();
    await Promise.all(
      all.filter((one) => typeof one === "string" && one.startsWith(PREFIX)).map((one) => del(one)),
    );
  } catch {
    // No IndexedDB (private mode): nothing was kept.
  }
}
