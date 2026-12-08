/**
 * Every read the console makes, under one set of query keys.
 *
 * The change log stream (`live.ts`) invalidates these keys when a commit
 * touches what they show, so screens never poll.
 */
import { keepPreviousData, useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { isCommitSha } from "@/domain/code";
import type { ChangeDiffResponse } from "@/gen/ChangeDiffResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeLogPage } from "@/gen/ChangeLogPage";
import type { CodeFileResponse } from "@/gen/CodeFileResponse";
import type { CodeTreeResponse } from "@/gen/CodeTreeResponse";
import type { ListAgentsResponse } from "@/gen/ListAgentsResponse";
import type { ListAgentTokensResponse } from "@/gen/ListAgentTokensResponse";
import type { ListChangesResponse } from "@/gen/ListChangesResponse";
import type { ListConnectionsResponse } from "@/gen/ListConnectionsResponse";
import type { ListProjectsResponse } from "@/gen/ListProjectsResponse";
import type { ListRepositoriesResponse } from "@/gen/ListRepositoriesResponse";
import type { ListTagsResponse } from "@/gen/ListTagsResponse";
import type { ListTasksResponse } from "@/gen/ListTasksResponse";
import type { MeResponse } from "@/gen/MeResponse";
import type { PlacementPolicyResponse } from "@/gen/PlacementPolicyResponse";
import type { ResourceKind } from "@/gen/ResourceKind";
import type { ResourceTreeResponse } from "@/gen/ResourceTreeResponse";
import type { RunnerHostList } from "@/gen/RunnerHostList";
import type { TaskDetailResponse } from "@/gen/TaskDetailResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { TrackerContainer } from "@/gen/TrackerContainer";
import type { TrackerPage } from "@/gen/TrackerPage";
import { api } from "./client";

/** Prefixes that match every query of one kind, to invalidate them all at
 * once: `scopes.tasks` matches the task list of every project. Each key
 * below starts with its scope, so the two cannot drift apart. */
export const scopes = {
  projects: ["projects"],
  repositories: ["repositories"],
  agents: ["agents"],
  tasks: ["tasks"],
  changes: ["changes"],
  tags: ["tags"],
  resourceLogs: ["logs", "resource"],
  connections: ["connections"],
  attemptMessages: ["attempt-messages"],
} as const;

export const keys = {
  me: ["me"] as const,
  agentDrains: [...scopes.agents, "drains"] as const,
  attemptMessages: (task: string) => [...scopes.attemptMessages, task] as const,
  projects: scopes.projects,
  repositories: (project: string) => [...scopes.repositories, project] as const,
  agents: (project: string) => [...scopes.agents, project] as const,
  agentTokens: (agent: string) => [...scopes.agents, "tokens", agent] as const,
  runnerHosts: () => [...scopes.agents, "runner-hosts"] as const,
  placementPolicy: (project: string) => ["placement-policy", project] as const,
  tasks: (project: string) => [...scopes.tasks, project] as const,
  task: (id: string) => ["task", id] as const,
  changes: (project: string) => [...scopes.changes, project] as const,
  taskChanges: (task: string) => [...scopes.changes, "task", task] as const,
  change: (id: string | null) => ["change", id] as const,
  /** Under `change`, so whatever marks a change stale marks its integration too. */
  integration: (id: string | null) => ["change", id, "integration"] as const,
  /** Not under `change`: a change's base and result never move, so neither does its diff. */
  diff: (id: string | null) => ["diff", id] as const,
  tags: (resource: string, id: string) => [...scopes.tags, resource, id] as const,
  tree: (resource: string, id: string) => ["tree", resource, id] as const,
  connections: scopes.connections,
  /** Under `connections`, so a new connection refreshes what it can reach. */
  discover: (connection: string) => [...scopes.connections, "discover", connection] as const,
  /** Not under `repositories`: a commit's files never change. */
  code: (repository: string, ref: string, kind: "tree" | "file", path: string) =>
    ["code", repository, ref, kind, path] as const,
  logs: (filters: LogFilters) => ["logs", filters] as const,
  logEntry: (id: number | undefined) => ["logs", "entry", id] as const,
  resourceLog: (resource: string, id: string) => [...scopes.resourceLogs, resource, id] as const,
  activity: (project: string, operation: string, since: string) =>
    ["logs", "activity", project, operation, since] as const,
};

/** Pages the console reads at most from a list; the API caps a page at 200. */
const MAX_PAGES = 5;
const PAGE = 200;

export function useMe(enabled = true) {
  return useQuery({
    queryKey: keys.me,
    queryFn: ({ signal }) => api.get<MeResponse>("/v1/me", undefined, signal),
    enabled,
    staleTime: 60_000,
  });
}

export function useProjects(enabled: boolean) {
  return useQuery({
    queryKey: keys.projects,
    queryFn: ({ signal }) => api.get<ListProjectsResponse>("/v1/projects", { limit: PAGE }, signal),
    enabled,
  });
}

export function useRepositories(project: string | null) {
  return useQuery({
    queryKey: keys.repositories(project ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListRepositoriesResponse>(
        "/v1/repositories",
        { project_id: project, limit: PAGE },
        signal,
      ),
    enabled: project !== null,
  });
}

/** A project's agents, to name lease holders. Operator only; agents get none. */
export function useAgents(project: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.agents(project ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListAgentsResponse>(`/v1/projects/${project}/agents`, undefined, signal),
    enabled: enabled && project !== null,
    staleTime: 60_000,
  });
}

/** An agent's keys, held by the identity service, without their secrets: what disabling it would stop. */
export function useAgentTokens(agent: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.agentTokens(agent),
    queryFn: ({ signal }) =>
      api.get<ListAgentTokensResponse>(`/identity/v1/agents/${agent}/tokens`, undefined, signal),
    enabled,
    staleTime: 0,
  });
}

/** Every runner host, with its availability while fresh. Administrators only. */
export function useRunnerHosts(enabled: boolean) {
  return useQuery({
    queryKey: keys.runnerHosts(),
    queryFn: ({ signal }) => api.get<RunnerHostList>("/v1/runner-hosts", undefined, signal),
    enabled,
    refetchInterval: 30_000,
  });
}

/** The project's placement policy, or the defaults as version 0. Operator only. */
export function usePlacementPolicy(project: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.placementPolicy(project ?? ""),
    queryFn: ({ signal }) =>
      api.get<PlacementPolicyResponse>(
        `/v1/projects/${project}/placement-policy`,
        undefined,
        signal,
      ),
    enabled: enabled && project !== null,
    staleTime: 60_000,
  });
}

export type TaskList = { tasks: TaskListItem[]; truncated: boolean };

/** Every task of the project, oldest first, following `next_after`. */
export function useTasks(project: string | null) {
  return useQuery({
    queryKey: keys.tasks(project ?? ""),
    queryFn: async ({ signal }): Promise<TaskList> => {
      const tasks: TaskListItem[] = [];
      let after: string | undefined;
      for (let page = 0; page < MAX_PAGES; page++) {
        const response = await api.get<ListTasksResponse>(
          "/v1/tasks",
          { project_id: project, limit: PAGE, after },
          signal,
        );
        tasks.push(...response.tasks);
        after = response.next_after ?? undefined;
        if (!after) return { tasks, truncated: false };
      }
      return { tasks, truncated: true };
    },
    enabled: project !== null,
    placeholderData: keepPreviousData,
  });
}

export function useTask(id: string) {
  return useQuery({
    queryKey: keys.task(id),
    queryFn: ({ signal }) => api.get<TaskDetailResponse>(`/v1/tasks/${id}`, undefined, signal),
  });
}

/** The project's changes across tasks, oldest first. The listing takes one
 * page, so the newest 200 are what an operator reviews. */
export function useChanges(project: string | null) {
  return useQuery({
    queryKey: keys.changes(project ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListChangesResponse>("/v1/changes", { project_id: project, limit: PAGE }, signal),
    enabled: project !== null,
    placeholderData: keepPreviousData,
  });
}

export function useTaskChanges(task: string) {
  return useQuery({
    queryKey: keys.taskChanges(task),
    queryFn: ({ signal }) => api.get<ListChangesResponse>("/v1/changes", { task_id: task }, signal),
  });
}

/** A change's pull request, checks, verdicts, and the policy they meet. */
export function useChangeIntegration(id: string | null) {
  return useQuery({
    queryKey: keys.integration(id),
    queryFn: ({ signal }) =>
      api.get<ChangeIntegrationResponse>(`/v1/changes/${id}/integration`, undefined, signal),
    enabled: id !== null,
  });
}

/** What a change does to its base, asked of the Git host through the API. The
 * answer cannot change, so it is read once. */
export function useChangeDiff(id: string | null) {
  return useQuery({
    queryKey: keys.diff(id),
    queryFn: ({ signal }) =>
      api.get<ChangeDiffResponse>(`/v1/changes/${id}/diff`, undefined, signal),
    enabled: id !== null,
    staleTime: Number.POSITIVE_INFINITY,
  });
}

export function useTags(resource: ResourceKind, id: string) {
  return useQuery({
    queryKey: keys.tags(resource, id),
    queryFn: ({ signal }) =>
      api.get<ListTagsResponse>(`/v1/tags/${resource}/${id}`, undefined, signal),
  });
}

/** What deleting `id` removes, fetched when the dialog opens. */
export function useTree(resource: ResourceKind, id: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.tree(resource, id),
    queryFn: ({ signal }) =>
      api.get<ResourceTreeResponse>(`/v1/tree/${resource}/${id}`, undefined, signal),
    enabled,
    staleTime: 0,
  });
}

export type LogFilters = {
  actor_kind?: "operator" | "agent" | "worker" | "user";
  table?: string;
  operation?: string;
  resource?: string;
};

/** The change log, newest first, a page at a time. With `resource` it reads
 * that resource's history, which includes rows that reference it. */
export function useLogs(filters: LogFilters, enabled: boolean) {
  return useInfiniteQuery({
    queryKey: keys.logs(filters),
    queryFn: ({ pageParam, signal }) => {
      const { resource, ...query } = filters;
      const path = resource ? resourceLogPath(resource) : "/v1/logs";
      return api.get<ChangeLogPage>(path, { ...query, limit: 100, before: pageParam }, signal);
    },
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (page) => page.next_before ?? undefined,
    enabled,
  });
}

/** The history of one resource. The API files history by ID alone: the kind
 * in the path must be a resource kind but does not narrow the result, and a
 * change, which has no kind of its own, is read the same way. */
function resourceLogPath(id: string, resource: ResourceKind = "task"): string {
  return `/v1/logs/${resource}/${id}`;
}

/** Every change log entry filed under one resource, newest first. */
export function useResourceLog(id: string, enabled: boolean, resource: ResourceKind = "task") {
  return useQuery({
    queryKey: keys.resourceLog(resource, id),
    queryFn: async ({ signal }) => {
      const entries: ChangeLogEntry[] = [];
      let before: number | undefined;
      for (let page = 0; page < MAX_PAGES; page++) {
        const response = await api.get<ChangeLogPage>(
          resourceLogPath(id, resource),
          { limit: PAGE, before },
          signal,
        );
        entries.push(...response.entries);
        before = response.next_before ?? undefined;
        if (before === undefined) break;
      }
      return entries;
    },
    enabled,
  });
}

/** Transactions that ran `operation` since `since`, newest first, for the
 * throughput chart: each claim or proposal writes several rows in one. */
export function useActivity(
  project: string | null,
  operation: string,
  since: string,
  enabled: boolean,
) {
  return useQuery({
    queryKey: keys.activity(project ?? "", operation, since),
    queryFn: async ({ signal }) => {
      const entries: ChangeLogEntry[] = [];
      let before: number | undefined;
      let truncated = true;
      for (let page = 0; page < MAX_PAGES; page++) {
        const response = await api.get<ChangeLogPage>(
          "/v1/logs",
          { operation, since, limit: PAGE, before },
          signal,
        );
        entries.push(...response.entries);
        before = response.next_before ?? undefined;
        if (before === undefined) {
          truncated = false;
          break;
        }
      }
      return { entries, truncated };
    },
    enabled: enabled && project !== null,
    staleTime: 30_000,
  });
}

/** The connections to Git hosts, without their credentials. Operator only. */
export function useConnections(enabled: boolean) {
  return useQuery({
    queryKey: keys.connections,
    queryFn: ({ signal }) =>
      api.get<ListConnectionsResponse>("/v1/connections", { limit: PAGE }, signal),
    enabled,
  });
}

/** The repositories a connection can reach, a page at a time. */
export function useDiscoveredRepositories(connection: string, enabled: boolean) {
  return useInfiniteQuery({
    queryKey: keys.discover(connection),
    queryFn: ({ pageParam, signal }) =>
      api.get<TrackerPage<TrackerContainer>>(
        `/v1/connections/${connection}/discover`,
        { limit: 30, cursor: pageParam },
        signal,
      ),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
    enabled,
    staleTime: 60_000,
  });
}

/** One directory of a repository at `ref`, asked of its Git host. A commit
 * never changes, so one is read once; a branch is read again after a while. */
export function useCodeTree(repository: string | null, ref: string | undefined, path: string) {
  return useQuery({
    queryKey: keys.code(repository ?? "", ref ?? "", "tree", path),
    queryFn: ({ signal }) =>
      api.get<CodeTreeResponse>(`/v1/repositories/${repository}/tree`, { path, ref }, signal),
    enabled: repository !== null,
    staleTime: isCommitSha(ref) ? Number.POSITIVE_INFINITY : 30_000,
    placeholderData: keepPreviousData,
  });
}

/** One file of a repository at `ref`; `path` null reads nothing. */
export function useCodeFile(
  repository: string | null,
  ref: string | undefined,
  path: string | null,
) {
  return useQuery({
    queryKey: keys.code(repository ?? "", ref ?? "", "file", path ?? ""),
    queryFn: ({ signal }) =>
      api.get<CodeFileResponse>(`/v1/repositories/${repository}/file`, { path, ref }, signal),
    enabled: repository !== null && path !== null,
    staleTime: isCommitSha(ref) ? Number.POSITIVE_INFINITY : 30_000,
  });
}
