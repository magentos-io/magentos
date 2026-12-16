/**
 * The console's navigation: the screens where the work happens, then three
 * sections (the project, the organization, the activity), each entry once.
 * Pages about the same thing share one entry and show as its tabs, so an
 * entry's name says where everything about it lives. The sidebar draws the
 * groups, the shell draws an entry's title and tabs, and the command palette
 * lists every page, so all three offer the same pages to the same caller.
 */

export type NavPath =
  | "/"
  | "/chat"
  | "/tasks"
  | "/reviews"
  | "/capacity"
  | "/insights"
  | "/changes"
  | "/graph"
  | "/agents"
  | "/code"
  | "/connections"
  | "/organization"
  | "/members"
  | "/access"
  | "/project"
  | "/secrets"
  | "/inventory"
  | "/verification"
  | "/kits"
  | "/log"
  | "/dead-letters"
  | "/shell"
  | "/account";

/** One page of an entry that has several. */
export type NavTab = { to: NavPath; label: string; keys?: string };

export type NavLeaf = {
  id: string;
  to: NavPath;
  label: string;
  /** The `g` hotkey, as the palette prints it. */
  keys?: string;
  /** The pages of the entry, its own first, when it has more than one. */
  tabs?: NavTab[];
};

/** What the caller may open, from `GET /v1/me`. */
export type NavAccess = {
  /** An operator or a user: everything but an agent, which sees its project only. */
  readsCatalog: boolean;
  readsCode: boolean;
  managesCatalog: boolean;
  managesAgents: boolean;
  setsSecrets: boolean;
  managesGuardrails: boolean;
  managesSkills: boolean;
  watchesAttempts: boolean;
  readsLog: boolean;
  retriesDeliveries: boolean;
  usesShell: boolean;
};

export const PROJECT_SETTINGS_SECTIONS = [
  { id: "general", label: "General" },
  { id: "repositories", label: "Repositories" },
  { id: "secrets", label: "Secrets" },
  { id: "tags", label: "Tags" },
  { id: "danger", label: "Danger zone" },
] as const;

const when = <T>(allowed: boolean, value: T): T[] => (allowed ? [value] : []);

/** An entry with the tabs the caller may open; one tab left is no tabs. */
function leaf(entry: Omit<NavLeaf, "tabs">, tabs: NavTab[] = []): NavLeaf {
  return tabs.length > 1 ? { ...entry, tabs } : entry;
}

/** The screens where the work happens, at the top of the sidebar. */
export function screens(access: NavAccess): NavLeaf[] {
  return [
    { id: "atelier", to: "/", label: "Atelier", keys: "G O" },
    ...when(access.watchesAttempts, {
      id: "chat",
      to: "/chat",
      label: "Discussions",
      keys: "G U",
    } satisfies NavLeaf),
    { id: "tasks", to: "/tasks", label: "Tasks", keys: "G T" },
    { id: "reviews", to: "/reviews", label: "Reviews", keys: "G V" },
    ...when(
      access.managesAgents,
      leaf({ id: "agents", to: "/capacity", label: "Agents", keys: "G Y" }, [
        { to: "/capacity", label: "Capacity and placement", keys: "G Y" },
        { to: "/agents", label: "Enrolled agents and tokens", keys: "G A" },
      ]),
    ),
    { id: "insights", to: "/insights", label: "Insights", keys: "G I" },
  ];
}

export type NavSection = { id: string; title: string; items: NavLeaf[] };

/** The sections under the screens; a section with nothing to open is left out. */
export function sections(access: NavAccess): NavSection[] {
  const all: NavSection[] = [
    {
      id: "project",
      title: "Project",
      items: [
        ...when(access.readsCode, {
          id: "code",
          to: "/code",
          label: "Code",
          keys: "G R",
        } satisfies NavLeaf),
        ...when(access.managesSkills || access.managesGuardrails, {
          id: "inventory",
          to: "/inventory",
          label: "Skills and guardrails",
          keys: "G E",
        } satisfies NavLeaf),
        ...when(
          access.managesCatalog,
          leaf({ id: "project-settings", to: "/project", label: "Project settings", keys: "G P" }, [
            { to: "/project", label: "Settings and repositories", keys: "G P" },
            { to: "/verification", label: "Tests and reviews" },
            { to: "/kits", label: "Languages (kits) and access" },
          ]),
        ),
      ],
    },
    {
      id: "organization",
      title: "Organization",
      items: [
        ...when(
          access.readsCatalog,
          leaf({ id: "members", to: "/members", label: "Members and roles", keys: "G M" }, [
            { to: "/members", label: "Members and groups", keys: "G M" },
            { to: "/access", label: "Roles and access", keys: "G Z" },
          ]),
        ),
        ...when(access.managesCatalog, {
          id: "connections",
          to: "/connections",
          label: "Connections",
          keys: "G N",
        } satisfies NavLeaf),
        ...when(access.setsSecrets, {
          id: "secrets",
          to: "/secrets",
          label: "Secrets",
          keys: "G K",
        } satisfies NavLeaf),
        ...when(access.readsCatalog, {
          id: "organization",
          to: "/organization",
          label: "Organization profile",
          keys: "G H",
        } satisfies NavLeaf),
      ],
    },
    {
      id: "activity",
      title: "Activity",
      items: [
        leaf({ id: "history", to: "/changes", label: "History", keys: "G C" }, [
          { to: "/changes", label: "Every change", keys: "G C" },
          ...when(access.readsLog, {
            to: "/log",
            label: "Change log",
            keys: "G L",
          } satisfies NavTab),
        ]),
        { id: "graph", to: "/graph", label: "Task graph", keys: "G G" },
        ...when(access.retriesDeliveries, {
          id: "dead-letters",
          to: "/dead-letters",
          label: "Dead letters",
          keys: "G D",
        } satisfies NavLeaf),
        ...when(access.usesShell, {
          id: "shell",
          to: "/shell",
          label: "Web terminal",
          keys: "G X",
        } satisfies NavLeaf),
      ],
    },
  ];
  return all.filter((section) => section.items.length > 0);
}

/** Your own account, at the foot of the sidebar. */
export const ACCOUNT: NavLeaf = {
  id: "account",
  to: "/account",
  label: "Your account",
  keys: "G S",
};

const matches = (path: NavPath, pathname: string) =>
  path === "/" ? pathname === "/" : pathname === path || pathname.startsWith(`${path}/`);

/** Where the page sits: its entry, the tab it shows, and the section, if any. */
export type NavPlace = { entry: NavLeaf; tab?: NavTab; section?: NavSection };

/** The entry the path belongs to: a task's page is the board's, the change
 * log is History's. */
export function placeOf(pathname: string, access: NavAccess): NavPlace | null {
  const owns = (entry: NavLeaf) =>
    entry.tabs
      ? entry.tabs.find((tab) => matches(tab.to, pathname))
      : matches(entry.to, pathname)
        ? true
        : undefined;
  for (const entry of screens(access)) {
    const found = owns(entry);
    if (found) return { entry, tab: found === true ? undefined : found };
  }
  for (const section of sections(access)) {
    for (const entry of section.items) {
      const found = owns(entry);
      if (found) return { entry, section, tab: found === true ? undefined : found };
    }
  }
  if (matches(ACCOUNT.to, pathname)) return { entry: ACCOUNT };
  return null;
}

/** The id of the sidebar entry the path belongs to, if any. */
export function currentEntry(pathname: string, access: NavAccess): string | null {
  return placeOf(pathname, access)?.entry.id ?? null;
}

/** Every page, flat, as the command palette lists them, under its section's name. */
export function pages(access: NavAccess): (NavLeaf & { section: string })[] {
  type Page = NavLeaf & { section: string };
  const flat = (entry: NavLeaf, section: string): Page[] =>
    entry.tabs
      ? entry.tabs.map((tab) => ({
          id: `${entry.id}:${tab.to}`,
          to: tab.to,
          keys: tab.keys,
          label: `${entry.label} · ${tab.label}`,
          section,
        }))
      : [{ ...entry, section }];
  return [
    ...screens(access).flatMap((entry) => flat(entry, "Screens")),
    ...sections(access).flatMap((section) =>
      section.items.flatMap((entry) => flat(entry, section.title)),
    ),
    { ...ACCOUNT, section: "Account" },
  ];
}
