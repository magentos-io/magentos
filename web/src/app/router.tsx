/**
 * The console's routes. Each screen keeps its view state (period, filters,
 * selection, tab) in the URL, so a link shows exactly what its sender saw.
 */
import {
  createRootRoute,
  createRoute,
  createRouter,
  lazyRouteComponent,
  Outlet,
} from "@tanstack/react-router";
import { useEffect, useSyncExternalStore } from "react";
import { ApiError } from "@/api/client";
import { queryClient } from "@/api/query-client";
import { getToken, onTokenChange } from "@/api/session";
import { AppShell } from "@/app/layout/AppShell";
import { Empty } from "@/components/ui/empty";
import { RANGES, type Range } from "@/domain/buckets";
import { LoginPage } from "@/features/auth/LoginPage";
import { CHANGE_FILTERS, type ChangeFilter } from "@/features/changes/search-params";
import type { CodeSearch } from "@/features/code/search-params";
import { ACTOR_FILTERS, type ActorFilter } from "@/features/log/search-params";
import { TASK_TABS, type TaskTab } from "@/features/tasks/search-params";
import { WorkspaceProvider } from "@/workspace/context";

function useToken() {
  return useSyncExternalStore(onTokenChange, getToken);
}

function Root() {
  const token = useToken();
  useEffect(() => {
    if (!token) queryClient.clear();
  }, [token]);
  if (!token) return <LoginPage />;
  return (
    <WorkspaceProvider
      key={token}
      fallback={({ error }) =>
        error ? (
          <LoginPage
            reason={error instanceof ApiError ? error.message : "The API could not be reached."}
          />
        ) : (
          <Empty className="py-24">Connecting to the Magentos API…</Empty>
        )
      }
    >
      <AppShell>
        <Outlet />
      </AppShell>
    </WorkspaceProvider>
  );
}

const oneOf =
  <T extends string>(values: readonly T[]) =>
  (value: unknown): T | undefined =>
    values.includes(value as T) ? (value as T) : undefined;
const text = (value: unknown) => (typeof value === "string" && value ? value : undefined);

// Every screen loads on first visit; React Flow and ELK only with the graph.
const rootRoute = createRootRoute({
  component: Root,
  notFoundComponent: () => <Empty className="py-12">No such page.</Empty>,
});

const overviewRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  component: lazyRouteComponent(() => import("@/features/overview/OverviewPage"), "OverviewPage"),
  validateSearch: (search: Record<string, unknown>): { range?: Range } => ({
    range: oneOf<Range>(RANGES.map((range) => range.value))(search.range),
  }),
});

const tasksRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tasks",
  component: lazyRouteComponent(() => import("@/features/tasks/TasksPage"), "TasksPage"),
  validateSearch: (search: Record<string, unknown>): { status?: string; q?: string } => ({
    status: text(search.status),
    q: text(search.q),
  }),
});

const taskRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tasks/$taskId",
  component: lazyRouteComponent(() => import("@/features/tasks/TaskPage"), "TaskPage"),
  validateSearch: (search: Record<string, unknown>): { tab?: TaskTab } => ({
    tab: oneOf<TaskTab>(TASK_TABS)(search.tab),
  }),
});

const changesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/changes",
  component: lazyRouteComponent(() => import("@/features/changes/ChangesPage"), "ChangesPage"),
  validateSearch: (
    search: Record<string, unknown>,
  ): { status?: ChangeFilter; change?: string } => ({
    status: oneOf<ChangeFilter>(CHANGE_FILTERS)(search.status),
    change: text(search.change),
  }),
});

const logRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/log",
  component: lazyRouteComponent(() => import("@/features/log/LogPage"), "LogPage"),
  validateSearch: (
    search: Record<string, unknown>,
  ): { actor?: ActorFilter; table?: string; resource?: string; entry?: number } => ({
    actor: oneOf<ActorFilter>(ACTOR_FILTERS)(search.actor),
    table: text(search.table),
    resource: text(search.resource),
    entry:
      Number.isSafeInteger(Number(search.entry)) && search.entry !== undefined
        ? Number(search.entry)
        : undefined,
  }),
});

const graphRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/graph",
  component: lazyRouteComponent(() => import("@/features/graph/GraphPage"), "GraphPage"),
  validateSearch: (search: Record<string, unknown>): { node?: string; finished?: boolean } => ({
    node: text(search.node),
    finished: search.finished === true || search.finished === "true" ? true : undefined,
  }),
});

const agentsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/agents",
  component: lazyRouteComponent(() => import("@/features/agents/AgentsPage"), "AgentsPage"),
});

const codeRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/code",
  component: lazyRouteComponent(() => import("@/features/code/CodePage"), "CodePage"),
  validateSearch: (search: Record<string, unknown>): CodeSearch => ({
    repo: text(search.repo),
    ref: text(search.ref),
    at: text(search.at),
    dir: text(search.dir),
    file: text(search.file),
  }),
});

const connectionsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/connections",
  component: lazyRouteComponent(
    () => import("@/features/connections/ConnectionsPage"),
    "ConnectionsPage",
  ),
});

/** Where GitHub returns the browser after the operator authorizes. */
const oauthCallbackRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/oauth/callback",
  component: lazyRouteComponent(
    () => import("@/features/connections/OAuthCallbackPage"),
    "OAuthCallbackPage",
  ),
  validateSearch: (
    search: Record<string, unknown>,
  ): { code?: string; state?: string; error?: string; error_description?: string } => ({
    code: text(search.code),
    state: text(search.state),
    error: text(search.error),
    error_description: text(search.error_description),
  }),
});

const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings",
  component: lazyRouteComponent(() => import("@/features/settings/SettingsPage"), "SettingsPage"),
});

/** The web shell, in a console built with it; otherwise no such page. */
const shellRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/shell",
  // Tested here rather than through SHELL_BUILT: the bundler folds the
  // constant only in the module that holds the import, and drops the screen.
  component:
    import.meta.env.VITE_MAGENTOS_SHELL === "1"
      ? lazyRouteComponent(() => import("@/features/shell/ShellPage"), "ShellPage")
      : () => <Empty className="py-12">No such page.</Empty>,
});

const routeTree = rootRoute.addChildren([
  overviewRoute,
  tasksRoute,
  taskRoute,
  changesRoute,
  logRoute,
  graphRoute,
  agentsRoute,
  codeRoute,
  connectionsRoute,
  oauthCallbackRoute,
  settingsRoute,
  shellRoute,
]);

export const router = createRouter({
  routeTree,
  defaultPreload: "intent",
  scrollRestoration: true,
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
