/**
 * Every read the console makes, under one set of query keys.
 *
 * The change log stream (`live.ts`) invalidates these keys when a commit
 * touches what they show, so screens never poll.
 */
import { keepPreviousData, useInfiniteQuery, useQueries, useQuery } from "@tanstack/react-query";
import { isCommitSha } from "@/domain/code";
import type { CapabilityListResponse } from "@/gen/CapabilityListResponse";
import type { ChangeDiffResponse } from "@/gen/ChangeDiffResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeLogPage } from "@/gen/ChangeLogPage";
import type { ChangeVerificationResponse } from "@/gen/ChangeVerificationResponse";
import type { CodeFileResponse } from "@/gen/CodeFileResponse";
import type { CodeTreeResponse } from "@/gen/CodeTreeResponse";
import type { DelegationResponse } from "@/gen/DelegationResponse";
import type { EffectiveVerificationResponse } from "@/gen/EffectiveVerificationResponse";
import type { GrantListResponse } from "@/gen/GrantListResponse";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import type { GuardrailSetResponse } from "@/gen/GuardrailSetResponse";
import type { InstructionScope } from "@/gen/InstructionScope";
import type { KitCatalogResponse } from "@/gen/KitCatalogResponse";
import type { KitImageList } from "@/gen/KitImageList";
import type { KitLayersResponse } from "@/gen/KitLayersResponse";
import type { ListAccountsResponse } from "@/gen/ListAccountsResponse";
import type { ListAgentsResponse } from "@/gen/ListAgentsResponse";
import type { ListAgentTokensResponse } from "@/gen/ListAgentTokensResponse";
import type { ListChangesResponse } from "@/gen/ListChangesResponse";
import type { ListConnectionsResponse } from "@/gen/ListConnectionsResponse";
import type { ListDeadLettersResponse } from "@/gen/ListDeadLettersResponse";
import type { ListEnvironmentChangesResponse } from "@/gen/ListEnvironmentChangesResponse";
import type { ListEnvironmentRevisionsResponse } from "@/gen/ListEnvironmentRevisionsResponse";
import type { ListEnvironmentsResponse } from "@/gen/ListEnvironmentsResponse";
import type { ListGroupMembersResponse } from "@/gen/ListGroupMembersResponse";
import type { ListGroupsResponse } from "@/gen/ListGroupsResponse";
import type { ListInstructionAssignmentsResponse } from "@/gen/ListInstructionAssignmentsResponse";
import type { ListInstructionsResponse } from "@/gen/ListInstructionsResponse";
import type { ListOrganizationsResponse } from "@/gen/ListOrganizationsResponse";
import type { ListProjectsResponse } from "@/gen/ListProjectsResponse";
import type { ListRepositoriesResponse } from "@/gen/ListRepositoriesResponse";
import type { ListRoleBindingsResponse } from "@/gen/ListRoleBindingsResponse";
import type { ListRolesResponse } from "@/gen/ListRolesResponse";
import type { ListSecretsResponse } from "@/gen/ListSecretsResponse";
import type { ListSkillAssignmentsResponse } from "@/gen/ListSkillAssignmentsResponse";
import type { ListSkillsResponse } from "@/gen/ListSkillsResponse";
import type { ListSyncLinksResponse } from "@/gen/ListSyncLinksResponse";
import type { ListTagsResponse } from "@/gen/ListTagsResponse";
import type { ListTasksResponse } from "@/gen/ListTasksResponse";
import type { ListUsersResponse } from "@/gen/ListUsersResponse";
import type { ListVariablesResponse } from "@/gen/ListVariablesResponse";
import type { MeResponse } from "@/gen/MeResponse";
import type { PlacementPolicyResponse } from "@/gen/PlacementPolicyResponse";
import type { RepositoryHeadResponse } from "@/gen/RepositoryHeadResponse";
import type { RequestListResponse } from "@/gen/RequestListResponse";
import type { ResourceKind } from "@/gen/ResourceKind";
import type { ResourceTreeResponse } from "@/gen/ResourceTreeResponse";
import type { RunnerHostList } from "@/gen/RunnerHostList";
import type { ScopeInstructionsResponse } from "@/gen/ScopeInstructionsResponse";
import type { ScopeRef } from "@/gen/ScopeRef";
import type { SkillScanResponse } from "@/gen/SkillScanResponse";
import type { TaskDetailResponse } from "@/gen/TaskDetailResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { TrackerContainer } from "@/gen/TrackerContainer";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import type { TrackerPage } from "@/gen/TrackerPage";
import type { VerificationSettingsResponse } from "@/gen/VerificationSettingsResponse";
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
  organizations: ["organizations"],
  secrets: ["secrets"],
  skills: ["skills"],
  instructions: ["instructions"],
  guardrails: ["guardrails"],
  groups: ["groups"],
  /** Roles and the bindings that give them. */
  roles: ["roles"],
  /** Users, and the identity service's accounts behind them. */
  users: ["users"],
  deadLetters: ["dead-letters"],
  attemptMessages: ["attempt-messages"],
} as const;

export const keys = {
  me: ["me"] as const,
  agentDrains: [...scopes.agents, "drains"] as const,
  attemptMessages: (task: string) => [...scopes.attemptMessages, task] as const,
  ticketProposals: (task: string) => ["ticket-proposals", task] as const,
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
  organizations: scopes.organizations,
  guardrails: (scope: GuardrailScope, id: string) => [...scopes.guardrails, scope, id] as const,
  verification: (scope: GuardrailScope, id: string) => ["verification", scope, id] as const,
  kitCatalog: () => ["kits", "catalog"] as const,
  kitLayers: (scope: ScopeRef) => ["kits", "layers", scope.scope, scope.id ?? ""] as const,
  kitImages: (scope: ScopeRef) => ["kits", "images", scope.scope, scope.id ?? ""] as const,
  accessCapabilities: () => ["access", "capabilities"] as const,
  accessGrants: () => ["access", "grants"] as const,
  accessRequests: (status: string) => ["access", "requests", status] as const,
  delegation: (scope: ScopeRef) => ["access", "delegation", scope.scope, scope.id ?? ""] as const,
  /** Under `change`, so whatever marks a change stale marks its verification too. */
  changeVerification: (id: string | null) => ["change", id, "verification"] as const,
  skills: (organization: string) => [...scopes.skills, organization] as const,
  skillScan: (skill: string) => [...scopes.skills, "scan", skill] as const,
  skillAssignments: (skill: string) => [...scopes.skills, "assignments", skill] as const,
  instructions: (organization: string) => [...scopes.instructions, organization] as const,
  instructionScan: (id: string) => [...scopes.instructions, "scan", id] as const,
  instructionAssignments: (id: string) => [...scopes.instructions, "assignments", id] as const,
  /** Under `instructions`, so any change to one shows on every scope's view. */
  scopeInstructions: (scope: InstructionScope, id: string) =>
    [...scopes.instructions, "effective", scope, id] as const,
  secrets: (scope: SecretOwner, id: string) => [...scopes.secrets, scope, id] as const,
  environments: (scope: SecretOwner, id: string) =>
    [...scopes.secrets, "environments", scope, id] as const,
  variables: (scope: SecretOwner, id: string) =>
    [...scopes.secrets, "variables", scope, id] as const,
  environmentHistory: (scope: SecretOwner, id: string, name: string) =>
    [...scopes.secrets, "history", scope, id, name] as const,
  environmentChanges: (scope: SecretOwner, id: string) =>
    [...scopes.secrets, "changes", scope, id] as const,
  syncLinks: (scope: SecretOwner, id: string) =>
    [...scopes.secrets, "sync-links", scope, id] as const,
  groups: (organization: string) => [...scopes.groups, organization] as const,
  /** Under `groups`, so a change to a group refreshes its members. */
  groupMembers: (group: string) => [...scopes.groups, "members", group] as const,
  users: scopes.users,
  deadLetters: scopes.deadLetters,
  roles: [...scopes.roles, "list"] as const,
  roleBindings: [...scopes.roles, "bindings"] as const,
  accounts: [...scopes.users, "accounts"] as const,
  /** Under `connections`, so a new connection refreshes what it can reach. */
  discover: (connection: string) => [...scopes.connections, "discover", connection] as const,
  /** Under `repositories`, so a repository's new connection reads its head again. */
  head: (repository: string) => [...scopes.repositories, "head", repository] as const,
  /** Under `connections`, so a reconnected connection lists its issues again. */
  issues: (connection: string, target: string) =>
    [...scopes.connections, "issues", connection, target] as const,
  /** Not under `repositories`: a commit's files never change. */
  code: (repository: string, ref: string, kind: "tree" | "file", path: string) =>
    ["code", repository, ref, kind, path] as const,
  logs: (filters: LogFilters) => ["logs", filters] as const,
  logEntry: (id: number | undefined) => ["logs", "entry", id] as const,
  resourceLog: (resource: string, id: string) => [...scopes.resourceLogs, resource, id] as const,
  activity: (project: string, operation: string, since: string) =>
    ["logs", "activity", project, operation, since] as const,
};

/** The kinds of principal or project whose secrets the API lists, as the
 * path names them. */
export type SecretOwner = "organizations" | "users" | "projects" | "repositories";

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

const fetchRepositories = (project: string | null, signal: AbortSignal) =>
  api.get<ListRepositoriesResponse>(
    "/v1/repositories",
    { project_id: project, limit: PAGE },
    signal,
  );

const fetchAgents = (project: string | null, signal: AbortSignal) =>
  api.get<ListAgentsResponse>(`/v1/projects/${project}/agents`, undefined, signal);

/** Every task of the project, oldest first, following `next_after`. */
async function fetchTasks(project: string | null, signal: AbortSignal): Promise<TaskList> {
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
}

const fetchChanges = (project: string | null, signal: AbortSignal) =>
  api.get<ListChangesResponse>("/v1/changes", { project_id: project, limit: PAGE }, signal);

export function useRepositories(project: string | null) {
  return useQuery({
    queryKey: keys.repositories(project ?? ""),
    queryFn: ({ signal }) => fetchRepositories(project, signal),
    enabled: project !== null,
  });
}

/** What the organization's home sums up for each of `projects`: their
 * tasks, changes, repositories, and, for the operator, agents. Under the same
 * keys as the single-project reads, so the screens share one cache. */
export function useProjectsData(projects: readonly string[], withAgents: boolean) {
  const tasks = useQueries({
    queries: projects.map((project) => ({
      queryKey: keys.tasks(project),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchTasks(project, signal),
    })),
  });
  const changes = useQueries({
    queries: projects.map((project) => ({
      queryKey: keys.changes(project),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchChanges(project, signal),
    })),
  });
  const repositories = useQueries({
    queries: projects.map((project) => ({
      queryKey: keys.repositories(project),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchRepositories(project, signal),
    })),
  });
  const agents = useQueries({
    queries: projects.map((project) => ({
      queryKey: keys.agents(project),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchAgents(project, signal),
      enabled: withAgents,
      staleTime: 60_000,
    })),
  });
  return { tasks, changes, repositories, agents };
}

/** A project's agents, to name lease holders. Operator only; agents get none. */
export function useAgents(project: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.agents(project ?? ""),
    queryFn: ({ signal }) => fetchAgents(project, signal),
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

/** The keys of several agents, under the keys `useAgentTokens` uses: what their cards sum up. */
export function useAgentTokensOf(agents: readonly string[], enabled: boolean) {
  return useQueries({
    queries: agents.map((agent) => ({
      queryKey: keys.agentTokens(agent),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.get<ListAgentTokensResponse>(`/identity/v1/agents/${agent}/tokens`, undefined, signal),
      enabled,
      staleTime: 30_000,
    })),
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

/** Every task of the project, oldest first (see `fetchTasks`). */
export function useTasks(project: string | null) {
  return useQuery({
    queryKey: keys.tasks(project ?? ""),
    queryFn: ({ signal }) => fetchTasks(project, signal),
    enabled: project !== null,
    placeholderData: keepPreviousData,
  });
}

export function useTask(id: string, enabled = true) {
  return useQuery({
    queryKey: keys.task(id),
    queryFn: ({ signal }) => api.get<TaskDetailResponse>(`/v1/tasks/${id}`, undefined, signal),
    enabled: enabled && id !== "",
  });
}

/** The project's changes across tasks, oldest first. The listing takes one
 * page, so the newest 200 are what an operator reviews. */
export function useChanges(project: string | null) {
  return useQuery({
    queryKey: keys.changes(project ?? ""),
    queryFn: ({ signal }) => fetchChanges(project, signal),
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

/** The tags of several resources of one kind, under the keys `useTags` uses. */
export function useTagsOf(resource: ResourceKind, ids: readonly string[]) {
  return useQueries({
    queries: ids.map((id) => ({
      queryKey: keys.tags(resource, id),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.get<ListTagsResponse>(`/v1/tags/${resource}/${id}`, undefined, signal),
    })),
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

/** Where the repository's default ref points now, asked of its Git host:
 * the base a new task starts from, and the tracker that lists its issues. */
export function useRepositoryHead(repository: string | null) {
  return useQuery({
    queryKey: keys.head(repository ?? ""),
    queryFn: ({ signal }) =>
      api.get<RepositoryHeadResponse>(`/v1/repositories/${repository}/head`, undefined, signal),
    enabled: repository !== null && repository !== "",
    staleTime: 30_000,
    retry: false,
  });
}

/** The open issues of `target`, read through `connection`, a page at a time. */
export function useTrackerIssues(connection: string | null, target: string | null) {
  return useInfiniteQuery({
    queryKey: keys.issues(connection ?? "", target ?? ""),
    queryFn: ({ pageParam, signal }) =>
      api.get<TrackerPage<TrackerIssue>>(
        `/v1/connections/${connection}/issues`,
        { target, state: "open", limit: 30, cursor: pageParam },
        signal,
      ),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
    enabled: connection !== null && target !== null,
    staleTime: 60_000,
    retry: false,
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

/** The organizations of the deployment, oldest first. */
export function useOrganizations(enabled: boolean) {
  return useQuery({
    queryKey: keys.organizations,
    queryFn: ({ signal }) =>
      api.get<ListOrganizationsResponse>("/v1/organizations", { limit: PAGE }, signal),
    enabled,
  });
}

/** A scope's guardrails, or an empty set as version 0. Operators only. */
export function useGuardrails(scope: GuardrailScope, id: string | null) {
  return useQuery({
    queryKey: keys.guardrails(scope, id ?? ""),
    queryFn: ({ signal }) =>
      api.get<GuardrailSetResponse>(`/v1/guardrails/${scope}/${id}`, undefined, signal),
    enabled: id !== null,
    retry: false,
  });
}

/** A scope's verification settings and what is in force for it. Operators only. */
export function useVerificationSettings(scope: GuardrailScope, id: string | null) {
  return useQuery({
    queryKey: keys.verification(scope, id ?? ""),
    queryFn: async ({ signal }) => {
      const [own, effective] = await Promise.all([
        api.get<VerificationSettingsResponse>(`/v1/verification/${scope}/${id}`, undefined, signal),
        api.get<EffectiveVerificationResponse>(
          `/v1/verification/${scope}/${id}/effective`,
          undefined,
          signal,
        ),
      ]);
      return { own, effective };
    },
    enabled: id !== null,
    retry: false,
  });
}

/** A change's tests and reviews. They move while agents work, so it asks again
 * every few seconds until the change is decided. */
export function useChangeVerification(id: string | null, open: boolean) {
  return useQuery({
    queryKey: keys.changeVerification(id),
    queryFn: ({ signal }) =>
      api.get<ChangeVerificationResponse>(`/v1/changes/${id}/verification`, undefined, signal),
    enabled: id !== null,
    refetchInterval: open ? 3000 : false,
  });
}

/** An organization's skills, by name. Operators only. */
export function useSkills(organization: string | null) {
  return useQuery({
    queryKey: keys.skills(organization ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListSkillsResponse>(`/v1/organizations/${organization}/skills`, undefined, signal),
    enabled: organization !== null,
    retry: false,
  });
}

/** What the scan finds in one skill as it reads now. */
export function useSkillScan(skill: string | null) {
  return useQuery({
    queryKey: keys.skillScan(skill ?? ""),
    queryFn: ({ signal }) =>
      api.get<SkillScanResponse>(`/v1/skills/${skill}/scan`, undefined, signal),
    enabled: skill !== null,
    retry: false,
  });
}

/** What one skill is assigned to. */
export function useSkillAssignments(skill: string | null) {
  return useQuery({
    queryKey: keys.skillAssignments(skill ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListSkillAssignmentsResponse>(`/v1/skills/${skill}/assignments`, undefined, signal),
    enabled: skill !== null,
    retry: false,
  });
}

/** An organization's instructions, by name. Operators only. */
export function useInstructions(organization: string | null) {
  return useQuery({
    queryKey: keys.instructions(organization ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListInstructionsResponse>(
        `/v1/organizations/${organization}/instructions`,
        undefined,
        signal,
      ),
    enabled: organization !== null,
    retry: false,
  });
}

/** What the scan finds in one instruction as it reads now. */
export function useInstructionScan(id: string | null) {
  return useQuery({
    queryKey: keys.instructionScan(id ?? ""),
    queryFn: ({ signal }) =>
      api.get<SkillScanResponse>(`/v1/instructions/${id}/scan`, undefined, signal),
    enabled: id !== null,
    retry: false,
  });
}

/** What one instruction is assigned to, and whether it is locked. */
export function useInstructionAssignments(id: string | null) {
  return useQuery({
    queryKey: keys.instructionAssignments(id ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListInstructionAssignmentsResponse>(
        `/v1/instructions/${id}/assignments`,
        undefined,
        signal,
      ),
    enabled: id !== null,
    retry: false,
  });
}

/** What the tasks of a node receive, and where each block comes from. */
export function useScopeInstructions(scope: InstructionScope, id: string | null) {
  return useQuery({
    queryKey: keys.scopeInstructions(scope, id ?? ""),
    queryFn: ({ signal }) =>
      api.get<ScopeInstructionsResponse>(
        "/v1/instructions/effective",
        { scope, scope_id: id ?? "" },
        signal,
      ),
    enabled: id !== null,
    retry: false,
  });
}

/** A scope's secrets, without their values. Administrators only; a
 * deployment without a secret store answers `404 SECRETS_DISABLED`. */
export function useSecrets(scope: SecretOwner, id: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.secrets(scope, id ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListSecretsResponse>(`/v1/${scope}/${id}/secrets`, undefined, signal),
    enabled: enabled && id !== null,
    retry: false,
  });
}

/** The environments a scope defines. Same permission and store as secrets. */
export function useEnvironments(scope: SecretOwner, id: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.environments(scope, id ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListEnvironmentsResponse>(`/v1/${scope}/${id}/environments`, undefined, signal),
    enabled: enabled && id !== null,
    retry: false,
  });
}

/** The variables a scope defines, with their values: they are not secret. */
export function useVariables(scope: SecretOwner, id: string | null, enabled: boolean) {
  return useQuery({
    queryKey: keys.variables(scope, id ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListVariablesResponse>(`/v1/${scope}/${id}/variables`, undefined, signal),
    enabled: enabled && id !== null,
    retry: false,
  });
}

/** The revisions of one environment, newest first. */
export function useEnvironmentHistory(
  scope: SecretOwner,
  id: string,
  name: string | null,
  enabled: boolean,
) {
  return useQuery({
    queryKey: keys.environmentHistory(scope, id, name ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListEnvironmentRevisionsResponse>(
        `/v1/${scope}/${id}/environments/${name}/history`,
        undefined,
        signal,
      ),
    enabled: enabled && name !== null,
    retry: false,
  });
}

/** What agents proposed to change in a scope's environments, still waiting. */
export function useEnvironmentChanges(scope: SecretOwner, id: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.environmentChanges(scope, id),
    queryFn: ({ signal }) =>
      api.get<ListEnvironmentChangesResponse>(
        `/v1/${scope}/${id}/environment-changes`,
        { pending: "true" },
        signal,
      ),
    enabled,
    retry: false,
  });
}

/** The sync links of a scope. */
export function useSyncLinks(scope: SecretOwner, id: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.syncLinks(scope, id),
    queryFn: ({ signal }) =>
      api.get<ListSyncLinksResponse>(`/v1/${scope}/${id}/sync-links`, undefined, signal),
    enabled,
    retry: false,
  });
}

/** The own secrets of each project, in the order of `projects`. */
export function useProjectSecrets(projects: readonly string[], enabled: boolean) {
  return useQueries({
    queries: projects.map((project) => ({
      queryKey: keys.secrets("projects", project),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.get<ListSecretsResponse>(`/v1/projects/${project}/secrets`, undefined, signal),
      enabled,
      retry: false,
    })),
  });
}

/** The deliveries the worker gave up on, newest first. Administrators only.
 * The outbox is not in the change log, so nothing marks this list stale:
 * it is read again every minute and whenever the window regains focus. */
export function useDeadLetters(enabled: boolean) {
  return useQuery({
    queryKey: keys.deadLetters,
    queryFn: ({ signal }) =>
      api.get<ListDeadLettersResponse>("/v1/dead-letters", undefined, signal),
    enabled,
    refetchInterval: 60_000,
  });
}

/** The groups of an organization, oldest first. */
export function useGroups(organization: string | null) {
  return useQuery({
    queryKey: keys.groups(organization ?? ""),
    queryFn: ({ signal }) =>
      api.get<ListGroupsResponse>(
        "/v1/groups",
        { organization_id: organization, limit: PAGE },
        signal,
      ),
    enabled: organization !== null,
  });
}

/** The direct members of each group, in the order of `groups`. */
export function useGroupMembers(groups: readonly string[]) {
  return useQueries({
    queries: groups.map((group) => ({
      queryKey: keys.groupMembers(group),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.get<ListGroupMembersResponse>(`/v1/groups/${group}/members`, { limit: PAGE }, signal),
    })),
  });
}

/** The users the control plane knows, oldest first. */
export function useUsers(enabled: boolean) {
  return useQuery({
    queryKey: keys.users,
    queryFn: ({ signal }) => api.get<ListUsersResponse>("/v1/users", { limit: PAGE }, signal),
    enabled,
  });
}

/** Every account of the identity service, with its status. Administrators
 * only. */
export function useAccounts(enabled: boolean) {
  return useQuery({
    queryKey: keys.accounts,
    queryFn: ({ signal }) => api.get<ListAccountsResponse>("/identity/v1/users", undefined, signal),
    enabled,
    retry: false,
  });
}

/** The language packs, presets, and tools the deployment knows. */
export function useKitCatalog() {
  return useQuery({
    queryKey: keys.kitCatalog(),
    queryFn: ({ signal }) => api.get<KitCatalogResponse>("/v1/kits/catalog", undefined, signal),
    retry: false,
  });
}

const scopeQuery = (scope: ScopeRef) =>
  scope.id === null ? { scope: scope.scope } : { scope: scope.scope, id: scope.id };

/** The kit settings of a scope and of every scope above it, widest first. */
export function useKitLayers(scope: ScopeRef | null) {
  return useQuery({
    queryKey: keys.kitLayers(scope ?? { scope: "deployment", id: null }),
    queryFn: ({ signal }) =>
      api.get<KitLayersResponse>("/v1/kits/layers", scope ? scopeQuery(scope) : undefined, signal),
    enabled: scope !== null,
    retry: false,
  });
}

/** The images of a scope's kits, newest first. They change while a runner builds. */
export function useKitImages(scope: ScopeRef | null) {
  return useQuery({
    queryKey: keys.kitImages(scope ?? { scope: "deployment", id: null }),
    queryFn: ({ signal }) =>
      api.get<KitImageList>("/v1/kits/images", scope ? scopeQuery(scope) : undefined, signal),
    enabled: scope !== null,
    refetchInterval: 5000,
    retry: false,
  });
}

/** Every capability the deployment offers. */
export function useAccessCapabilities() {
  return useQuery({
    queryKey: keys.accessCapabilities(),
    queryFn: ({ signal }) =>
      api.get<CapabilityListResponse>("/v1/access/capabilities", undefined, signal),
    retry: false,
  });
}

/** The live grants. Administrators only. */
export function useAccessGrants() {
  return useQuery({
    queryKey: keys.accessGrants(),
    queryFn: ({ signal }) => api.get<GrantListResponse>("/v1/access/grants", undefined, signal),
    retry: false,
  });
}

/** Agents' requests for capabilities, which wait for a person; asked again while open. */
export function useAccessRequests(status: string) {
  return useQuery({
    queryKey: keys.accessRequests(status),
    queryFn: ({ signal }) =>
      api.get<RequestListResponse>("/v1/access/requests", { status }, signal),
    refetchInterval: 5000,
    retry: false,
  });
}

/** Whether agents may ask for capabilities at a scope. */
export function useDelegation(scope: ScopeRef | null) {
  return useQuery({
    queryKey: keys.delegation(scope ?? { scope: "deployment", id: null }),
    queryFn: ({ signal }) =>
      api.get<DelegationResponse>(
        "/v1/access/delegation",
        scope ? scopeQuery(scope) : undefined,
        signal,
      ),
    enabled: scope !== null,
    retry: false,
  });
}

/** Every role, predefined first, with what it allows. */
export function useRoles(enabled: boolean) {
  return useQuery({
    queryKey: keys.roles,
    queryFn: ({ signal }) => api.get<ListRolesResponse>("/v1/roles", undefined, signal),
    enabled,
  });
}

/** The role bindings the caller may see. */
export function useRoleBindings(enabled: boolean) {
  return useQuery({
    queryKey: keys.roleBindings,
    queryFn: ({ signal }) =>
      api.get<ListRoleBindingsResponse>("/v1/role-bindings", { limit: PAGE }, signal),
    enabled,
  });
}

/** The groups of each organization, in the order of `organizations`; they
 * share a key with `useGroups`, so one change refreshes both. */
export function useOrganizationsGroups(organizations: readonly string[], enabled: boolean) {
  return useQueries({
    queries: organizations.map((organization) => ({
      queryKey: keys.groups(organization),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.get<ListGroupsResponse>(
          "/v1/groups",
          { organization_id: organization, limit: PAGE },
          signal,
        ),
      enabled,
    })),
  });
}
