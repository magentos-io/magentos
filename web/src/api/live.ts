/**
 * The change log stream, followed once for the whole console.
 *
 * `GET /v1/logs/stream` sends each committed transaction as one event. A
 * browser's EventSource cannot send the bearer token, so the stream is read
 * with fetch-event-source, which also resends `Last-Event-ID` when it
 * reconnects: the API then replays every commit after it, and nothing is
 * missed. Each commit invalidates the queries whose data it touched.
 */
import { fetchEventSource } from "@microsoft/fetch-event-source";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import { buildHeaders, decodeError } from "./client";
import { keys, scopes } from "./queries";
import { getToken } from "./session";

const COMMITTED_EVENT = "io.magentos.change_log.committed.v1";
/** Commits kept for the live panels; older ones are read over REST. */
const BUFFER = 500;
const MAX_BACKOFF_MS = 15_000;

type LiveStatus = "off" | "connecting" | "live" | "reconnecting" | "refused";

type Reconnect = {
  /** How long the stream was down, in milliseconds. */
  downForMs: number;
  /** Commits the API replayed from the last position received. */
  replayed: number;
  /** Position the stream resumed after. */
  from: string | null;
};

export type LiveState = {
  status: LiveStatus;
  /** Newest first. */
  commits: ChangeLogCommit[];
  reconnect: Reconnect | null;
  error: string | null;
};

class FatalStreamError extends Error {}

/** Query keys a commit may have made stale. */
export function invalidationsFor(commit: ChangeLogCommit): QueryKey[] {
  const stale = new Map<string, QueryKey>();
  const add = (key: QueryKey) => stale.set(JSON.stringify(key), key);
  for (const entry of commit.entries) {
    switch (entry.table) {
      case "tasks":
      case "leases":
        add(scopes.tasks);
        for (const id of entry.resources) add(keys.task(id));
        break;
      case "changes":
        add(scopes.changes);
        for (const id of entry.resources) {
          add(keys.change(id));
          add(keys.task(id));
        }
        break;
      case "change_integrations":
      case "change_checks":
      case "change_reviews":
        // Rows of the change's integration: they name the change, and its
        // status moves with them.
        add(scopes.changes);
        for (const id of entry.resources) add(keys.change(id));
        break;
      case "tags":
        add(scopes.tags);
        break;
      case "agents":
      case "agent_tokens":
      case "agent_drains":
      case "runner_hosts":
      case "runner_host_availability":
        add(scopes.agents);
        break;
      case "task_reservations":
        add(scopes.tasks);
        break;
      case "attempt_messages":
        add(scopes.attemptMessages);
        break;
      case "projects":
        add(scopes.projects);
        break;
      case "repositories":
        add(scopes.repositories);
        break;
      case "organizations":
        add(scopes.organizations);
        break;
      case "secrets":
        add(scopes.secrets);
        break;
      case "skills":
      case "skill_assignments":
        add(scopes.skills);
        break;
      case "instructions":
      case "instruction_assignments":
        add(scopes.instructions);
        break;
      case "guardrail_sets":
        add(scopes.guardrails);
        break;
      case "groups":
      case "group_members":
        add(scopes.groups);
        break;
      case "roles":
      case "role_bindings":
        add(scopes.roles);
        break;
      case "users":
        // An account's event rewrote the control plane's copy.
        add(scopes.users);
        break;
      default:
        break;
    }
    add(scopes.resourceLogs);
  }
  return [...stale.values()];
}

/** Every entry of `commits`, newest first. */
export function entriesOf(commits: ChangeLogCommit[]): ChangeLogEntry[] {
  return commits.flatMap((commit) => [...commit.entries].reverse());
}

let state: LiveState = { status: "off", commits: [], reconnect: null, error: null };
const listeners = new Set<() => void>();
let controller: AbortController | null = null;

function set(next: Partial<LiveState>) {
  state = { ...state, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useLive(): LiveState {
  return useSyncExternalStore(subscribe, () => state);
}

/** Starts following the stream, unless it already runs. */
export function startLive(queryClient: QueryClient) {
  if (controller) return;
  const abort = new AbortController();
  controller = abort;
  set({ status: "connecting", error: null });

  let pending = new Map<string, QueryKey>();
  let flush: ReturnType<typeof setTimeout> | null = null;
  const invalidate = (commit: ChangeLogCommit) => {
    for (const key of invalidationsFor(commit)) pending.set(JSON.stringify(key), key);
    if (flush !== null) return;
    flush = setTimeout(() => {
      const batch = pending;
      pending = new Map();
      flush = null;
      for (const queryKey of batch.values()) void queryClient.invalidateQueries({ queryKey });
    }, 250);
  };

  let failures = 0;
  let lostAt: number | null = null;
  let openedAt = 0;
  let lastPosition: string | null = null;
  let replayed = 0;

  void fetchEventSource("/v1/logs/stream", {
    signal: abort.signal,
    openWhenHidden: true,
    headers: Object.fromEntries(buildHeaders({}, getToken()).entries()),
    async onopen(response) {
      if (!response.ok) {
        const error = await decodeError(response, null);
        // 401 and 403 will not pass by retrying; anything else may.
        if (response.status === 401 || response.status === 403) {
          throw new FatalStreamError(error.message);
        }
        throw new Error(error.message);
      }
      failures = 0;
      openedAt = Date.now();
      if (lostAt !== null) {
        replayed = 0;
        set({
          status: "live",
          reconnect: { downForMs: openedAt - lostAt, replayed: 0, from: lastPosition },
        });
        lostAt = null;
      } else {
        set({ status: "live" });
      }
    },
    onmessage(message) {
      if (message.id) lastPosition = message.id;
      // The opening frame carries only the position the stream starts after.
      if (message.event !== COMMITTED_EVENT) return;
      const commit = JSON.parse(message.data) as ChangeLogCommit;
      const commits = [commit, ...state.commits].slice(0, BUFFER);
      if (state.reconnect && new Date(commit.committed_at).getTime() <= openedAt) {
        replayed += 1;
        set({ commits, reconnect: { ...state.reconnect, replayed } });
      } else {
        set({ commits });
      }
      invalidate(commit);
    },
    onclose() {
      // The API ends streams when it shuts down; resume like after a drop.
      throw new Error("the change log stream closed");
    },
    onerror(error) {
      if (error instanceof FatalStreamError) {
        set({ status: "refused", error: error.message });
        throw error;
      }
      lostAt ??= Date.now();
      failures += 1;
      set({ status: "reconnecting", error: error instanceof Error ? error.message : null });
      return Math.min(MAX_BACKOFF_MS, 500 * 2 ** failures);
    },
  }).catch(() => {
    // Refused or stopped: the state already says which.
  });
}

export function stopLive() {
  controller?.abort();
  controller = null;
  set({ status: "off", commits: [], reconnect: null, error: null });
}

export function dismissReconnect() {
  set({ reconnect: null });
}
