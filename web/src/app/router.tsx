/**
 * The console's routes. Each screen keeps its view state (period, filters,
 * selection, tab) in the URL, so a link shows exactly what its sender saw.
 */

import { PersistQueryClientProvider } from "@tanstack/react-query-persist-client";
import {
  createHashHistory,
  createRootRoute,
  createRoute,
  createRouter,
  lazyRouteComponent,
  Outlet,
  redirect,
  useLocation,
  useNavigate,
} from "@tanstack/react-router";
import { type ReactNode, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { ApiError } from "@/api/client";
import {
  BUILD_ID,
  cacheKeyFor,
  createIdbPersister,
  MAX_AGE_MS,
  mayPersist,
  userOf,
} from "@/api/persist";
import { queryClient } from "@/api/query-client";
import { getToken, onTokenChange } from "@/api/session";
import { CALLBACK_PATH, completeSignIn, refreshSession } from "@/api/sign-in";
import { AppShell } from "@/app/layout/AppShell";
import { Empty } from "@/components/ui/empty";
import { accessSearch } from "@/domain/access";
import { inventorySearch } from "@/domain/inventory";
import { externalOf, internalOf } from "@/domain/workspace-map";
import { LoginPage } from "@/features/auth/LoginPage";
import { CHANGE_FILTERS, type ChangeFilter } from "@/features/changes/search-params";
import type { CodeSearch } from "@/features/code/search-params";
import { validateInsightsSearch } from "@/features/insights/search-params";
import { ACTOR_FILTERS, type ActorFilter } from "@/features/log/search-params";
import { TASK_TABS, type TaskTab } from "@/features/tasks/search-params";
import { WorkspaceProvider } from "@/workspace/context";
import { clearUrlScope, getUrlScope, onUrlScopeChange, setUrlScope } from "@/workspace/url-scope";
import { MANIFESTS } from "./manifests";

function useToken() {
  return useSyncExternalStore(onTokenChange, getToken);
}

/** Where an identity provider's sign-in comes back: redeems its code, then
 * goes to the Atelier. */
function SignInCallback() {
  const navigate = useNavigate();
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    completeSignIn(new URLSearchParams(window.location.search))
      .then(() => {
        if (current) void navigate({ to: "/", replace: true });
      })
      .catch((failure: unknown) => {
        if (current) setError(failure instanceof Error ? failure.message : String(failure));
      });
    return () => {
      current = false;
    };
  }, [navigate]);
  if (error) return <LoginPage reason={error} />;
  return <Empty className="py-24">Signing in…</Empty>;
}

/** Keeps this user's lists across reloads (see `api/persist.ts`), when the token names one. */
function Persisted({ user, children }: { user: string | null; children: ReactNode }) {
  const options = useMemo(
    () =>
      user === null
        ? null
        : {
            persister: createIdbPersister(cacheKeyFor(user, window.location.origin)),
            maxAge: MAX_AGE_MS,
            buster: BUILD_ID,
            dehydrateOptions: {
              shouldDehydrateQuery: (query: {
                state: { status: string };
                queryKey: readonly unknown[];
              }) => query.state.status === "success" && mayPersist(query.queryKey),
            },
          },
    [user],
  );
  if (options === null) return <>{children}</>;
  return (
    <PersistQueryClientProvider client={queryClient} persistOptions={options}>
      {children}
    </PersistQueryClientProvider>
  );
}

function Root() {
  const token = useToken();
  const { pathname } = useLocation();
  // A session survives reloads in its cookie: try it before asking to sign in.
  const [restoring, setRestoring] = useState(() => !token && pathname !== CALLBACK_PATH);
  useEffect(() => {
    if (!restoring) return;
    void refreshSession().finally(() => setRestoring(false));
  }, [restoring]);
  useEffect(() => {
    if (!token) {
      queryClient.clear();
      clearUrlScope();
    }
  }, [token]);
  if (pathname === CALLBACK_PATH) return <SignInCallback />;
  if (restoring) return <Empty className="py-24">Connecting to the Magentos API…</Empty>;
  if (!token) return <LoginPage />;
  return (
    <Persisted user={userOf(token)}>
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
    </Persisted>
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

const atelierRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  component: lazyRouteComponent(() => import("@/features/atelier/AtelierPage"), "AtelierPage"),
});

const reviewsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/reviews",
  component: lazyRouteComponent(() => import("@/features/reviews/ReviewsPage"), "ReviewsPage"),
});

const capacityRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/capacity",
  component: lazyRouteComponent(() => import("@/features/capacity/CapacityPage"), "CapacityPage"),
});

const insightsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/insights",
  validateSearch: validateInsightsSearch,
  component: lazyRouteComponent(() => import("@/features/insights/InsightsPage"), "InsightsPage"),
});

const tasksRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tasks",
  component: lazyRouteComponent(() => import("@/features/tasks/TasksPage"), "TasksPage"),
  validateSearch: (
    search: Record<string, unknown>,
  ): { status?: string; q?: string; new?: boolean } => ({
    status: text(search.status),
    q: text(search.q),
    // The New task panel: open when the URL asks, so the palette can link to it.
    new: search.new === true || search.new === "1" || search.new === "true" ? true : undefined,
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
  validateSearch: (
    search: Record<string, unknown>,
  ): { project?: string; enroll?: true; agent?: string } => ({
    project: text(search.project),
    enroll:
      search.enroll === true || search.enroll === "1" || search.enroll === "true"
        ? true
        : undefined,
    agent: text(search.agent),
  }),
  component: lazyRouteComponent(() => import("@/features/agents/AgentsPage"), "AgentsPage"),
});

const chatRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/chat",
  component: lazyRouteComponent(() => import("@/features/chat/ChatPage"), "ChatPage"),
  validateSearch: (search: Record<string, unknown>): { task?: string; agent?: string } => ({
    task: text(search.task),
    agent: text(search.agent),
  }),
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

const organizationRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/organization",
  component: lazyRouteComponent(
    () => import("@/features/organization/OrganizationPage"),
    "OrganizationPage",
  ),
});

const membersRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/members",
  component: lazyRouteComponent(() => import("@/features/members/MembersPage"), "MembersPage"),
});

const accessRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/access",
  validateSearch: accessSearch,
  component: lazyRouteComponent(() => import("@/features/access/AccessPage"), "AccessPage"),
});

const projectSettingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/project",
  component: lazyRouteComponent(
    () => import("@/features/projects/ProjectSettingsPage"),
    "ProjectSettingsPage",
  ),
});

const secretsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/secrets",
  component: lazyRouteComponent(() => import("@/features/secrets/SecretsPage"), "SecretsPage"),
});

const inventoryRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/inventory",
  validateSearch: inventorySearch,
  component: lazyRouteComponent(
    () => import("@/features/inventory/InventoryPage"),
    "InventoryPage",
  ),
});

// Skills and guardrails moved into the inventory; the old addresses lead there.
const skillsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/skills",
  beforeLoad: () => {
    throw redirect({ to: "/inventory", search: { kind: "skills" } });
  },
});

const guardrailsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/guardrails",
  beforeLoad: () => {
    throw redirect({ to: "/inventory", search: { kind: "guardrails" } });
  },
});

const deadLettersRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/dead-letters",
  component: lazyRouteComponent(
    () => import("@/features/dead-letters/DeadLettersPage"),
    "DeadLettersPage",
  ),
});

/** The setup wizard: an organization, its connection, a project, an agent. */
const setupRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/setup",
  component: lazyRouteComponent(() => import("@/features/setup/SetupPage"), "SetupPage"),
});

const verificationRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/verification",
  component: lazyRouteComponent(
    () => import("@/features/verification/VerificationPage"),
    "VerificationPage",
  ),
});

const kitsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/kits",
  component: lazyRouteComponent(() => import("@/features/kits/KitsPage"), "KitsPage"),
});

const governanceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/governance",
  component: lazyRouteComponent(
    () => import("@/features/governance/GovernancePage"),
    "GovernancePage",
  ),
});

// The Settings hub gave way to the sidebar's sections; its address leads home.
const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings",
  beforeLoad: () => {
    throw redirect({ to: "/" });
  },
});

const accountRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/account",
  component: lazyRouteComponent(() => import("@/features/account/AccountPage"), "AccountPage"),
});

/** The web shell; it says so when the deployment does not offer it. xterm
 * loads only with it. */
const shellRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/shell",
  component: lazyRouteComponent(() => import("@/features/shell/ShellPage"), "ShellPage"),
});

const routeTree = rootRoute.addChildren([
  atelierRoute,
  reviewsRoute,
  capacityRoute,
  insightsRoute,
  tasksRoute,
  taskRoute,
  changesRoute,
  logRoute,
  graphRoute,
  agentsRoute,
  chatRoute,
  codeRoute,
  connectionsRoute,
  oauthCallbackRoute,
  organizationRoute,
  membersRoute,
  accessRoute,
  projectSettingsRoute,
  secretsRoute,
  inventoryRoute,
  skillsRoute,
  guardrailsRoute,
  deadLettersRoute,
  setupRoute,
  verificationRoute,
  kitsRoute,
  governanceRoute,
  settingsRoute,
  accountRoute,
  shellRoute,
]);

// The demo build lives in an iframe of a static site: hash URLs need no server rewrites.
const demo = import.meta.env.MODE === "demo";

export const router = createRouter({
  routeTree,
  history: demo ? createHashHistory() : undefined,
  // The address says where a page is: /o/<org>/p/<project>/agents/capacity.
  // Inside the app a page keeps its route (/capacity), so links stay typed;
  // the router translates at its edge, with the table of the manifests.
  rewrite: {
    input: ({ url }) => {
      const found = internalOf(url.pathname, MANIFESTS);
      if (!found) return url;
      setUrlScope(found.scope, "address");
      url.pathname = found.to;
      return url;
    },
    output: ({ url }) => {
      const address = externalOf(url.pathname, getUrlScope(), MANIFESTS);
      if (address) url.pathname = address;
      return url;
    },
  },
  defaultPreload: "intent",
  scrollRestoration: true,
  // The main column scrolls, not the window (app/layout/AppShell.tsx).
  scrollToTopSelectors: ["#main-scroll"],
});

// Picking another organization or project, or the workspace settling on its
// default, re-commits the page shown: same entry and tab, new scope.
{
  onUrlScopeChange((source) => {
    if (source !== "selection") return;
    const { pathname, search, hash } = router.state.location;
    void router.navigate({
      to: pathname as never,
      search: search as never,
      hash,
      replace: true,
    });
  });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
