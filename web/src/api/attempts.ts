/**
 * Watching attempts: the activity and output streams, and the reads beside
 * them (docs/API.md, "Watching attempts").
 *
 * The API ends each stream after a few minutes to check access again;
 * fetch-event-source reconnects, resending `Last-Event-ID`.
 */
import { fetchEventSource } from "@microsoft/fetch-event-source";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import type { AgentDrainList } from "@/gen/AgentDrainList";
import type { AttemptActivity } from "@/gen/AttemptActivity";
import type { AttemptActivityList } from "@/gen/AttemptActivityList";
import type { AttemptMessageList } from "@/gen/AttemptMessageList";
import type { AttemptOutputPage } from "@/gen/AttemptOutputPage";
import type { OutputLine } from "@/gen/OutputLine";
import type { TicketProposalList } from "@/gen/TicketProposalList";
import { api, buildHeaders, decodeError } from "./client";
import { keys } from "./queries";
import { getToken } from "./session";

const ACTIVITY_EVENT = "io.magentos.attempt.activity.v1";
const OUTPUT_EVENT = "io.magentos.attempt.output.v1";
const RETRY_MS = 2000;
/** Lines kept on screen. */
const TAIL = 2000;

class Refused extends Error {}

/**
 * Follows one stream until `signal` aborts or the API refuses the caller.
 * `EventSource` cannot send the bearer token, so fetch-event-source does.
 */
export function follow(
  path: string,
  event: string,
  signal: AbortSignal,
  onData: (data: string) => void,
  onError: (message: string | null) => void,
) {
  void fetchEventSource(path, {
    signal,
    openWhenHidden: true,
    headers: Object.fromEntries(buildHeaders({}, getToken()).entries()),
    async onopen(response) {
      if (!response.ok) {
        const error = await decodeError(response, null);
        if (response.status === 401 || response.status === 403) throw new Refused(error.message);
        throw new Error(error.message);
      }
      onError(null);
    },
    onmessage(message) {
      if (message.event === event) onData(message.data);
    },
    onclose() {
      throw new Error("the stream closed");
    },
    onerror(error) {
      if (error instanceof Refused) {
        onError(error.message);
        throw error;
      }
      return RETRY_MS;
    },
  }).catch(() => {
    // Refused or aborted: said already.
  });
}

/** What the live attempts are doing, as the API sends it. */
export function useAttemptActivity(enabled: boolean) {
  const [attempts, setAttempts] = useState<AttemptActivity[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const abort = new AbortController();
    follow(
      "/v1/attempts/stream",
      ACTIVITY_EVENT,
      abort.signal,
      (data) => setAttempts((JSON.parse(data) as AttemptActivityList).attempts),
      setError,
    );
    return () => abort.abort();
  }, [enabled]);
  return { attempts, error };
}

export type Output = { epoch: number; lines: OutputLine[] };

/** The output of a task's latest attempt, growing as it is written. */
export function useAttemptOutput(task: string) {
  const [output, setOutput] = useState<Output>({ epoch: 0, lines: [] });
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    setOutput({ epoch: 0, lines: [] });
    follow(
      `/v1/tasks/${task}/output/stream`,
      OUTPUT_EVENT,
      abort.signal,
      (data) => {
        const page = JSON.parse(data) as AttemptOutputPage;
        setOutput((current) => {
          const before = current.epoch === page.lease_epoch ? current.lines : [];
          return { epoch: page.lease_epoch, lines: [...before, ...page.lines].slice(-TAIL) };
        });
      },
      setError,
    );
    return () => abort.abort();
  }, [task]);
  return { output, error };
}

/** What was sent to a task's attempts, and where each message stands. */
export function useAttemptMessages(task: string) {
  return useQuery({
    queryKey: keys.attemptMessages(task),
    queryFn: ({ signal }) =>
      api.get<AttemptMessageList>(`/v1/tasks/${task}/messages`, undefined, signal),
    // The change log, which invalidates this, is the operator's alone.
    refetchInterval: 5000,
  });
}

/** The tickets a discussion's agent proposed, oldest first. */
export function useTicketProposals(task: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.ticketProposals(task),
    queryFn: ({ signal }) =>
      api.get<TicketProposalList>(`/v1/tasks/${task}/proposals`, undefined, signal),
    enabled,
    refetchInterval: 4000,
  });
}

/** The agents asked to drain. */
export function useAgentDrains(enabled: boolean) {
  return useQuery({
    queryKey: keys.agentDrains,
    queryFn: ({ signal }) => api.get<AgentDrainList>("/v1/agent-drains", undefined, signal),
    enabled,
    refetchInterval: 15_000,
  });
}
