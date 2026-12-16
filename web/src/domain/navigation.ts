/**
 * The console's navigation: the screens of the sidebar, where the work
 * happens, and the Settings hub, which keeps every page that is set once.
 * The sidebar draws the screens, the Settings page draws the hub, and the
 * command palette lists both, so all three offer the same pages to the same
 * caller.
 */

export type NavPath =
  | "/"
  | "/chat"
  | "/tasks"
  | "/reviews"
  | "/capacity"
  | "/insights"
  | "/settings"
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
  | "/log"
  | "/dead-letters"
  | "/shell"
  | "/account";

export type NavLeaf = {
  id: string;
  to: NavPath;
  /** A section of the page, without its `#`. */
  hash?: string;
  label: string;
  /** The `g` hotkey, as the palette prints it. */
  keys?: string;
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

/** The sidebar's screens the caller may open. */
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
    ...when(access.managesAgents, {
      id: "capacity",
      to: "/capacity",
      label: "Capacity",
      keys: "G Y",
    } satisfies NavLeaf),
    { id: "insights", to: "/insights", label: "Insights", keys: "G I" },
    ...when(access.managesSkills || access.managesGuardrails, {
      id: "inventory",
      to: "/inventory",
      label: "Inventory",
      keys: "G E",
    } satisfies NavLeaf),
  ];
}

export type SettingsGroup = { id: string; title: string; items: NavLeaf[] };

/** The Settings hub: what is set once, by theme; a group with nothing to open is left out. */
export function settingsGroups(access: NavAccess): SettingsGroup[] {
  const groups: SettingsGroup[] = [
    {
      id: "project",
      title: "Project",
      items: [
        ...when(access.managesCatalog, {
          id: "project-settings",
          to: "/project",
          label: "Project settings",
          keys: "G P",
        } satisfies NavLeaf),
        ...when(access.managesCatalog, {
          id: "project-repositories",
          to: "/project",
          hash: "repositories",
          label: "Repositories and .magentos.toml",
        } satisfies NavLeaf),
        ...when(access.managesAgents, {
          id: "placement",
          to: "/capacity",
          hash: "placement",
          label: "Placement rules",
        } satisfies NavLeaf),
        ...when(access.managesCatalog, {
          id: "verification",
          to: "/verification",
          label: "Tests and reviews",
        } satisfies NavLeaf),
        ...when(access.readsCode, {
          id: "code",
          to: "/code",
          label: "Source code",
          keys: "G R",
        } satisfies NavLeaf),
      ],
    },
    {
      id: "access",
      title: "Access",
      items: [
        ...when(access.readsCatalog, {
          id: "members",
          to: "/members",
          label: "Members and groups",
          keys: "G M",
        } satisfies NavLeaf),
        ...when(access.readsCatalog, {
          id: "access",
          to: "/access",
          label: "Roles and access",
          keys: "G Z",
        } satisfies NavLeaf),
        ...when(access.managesAgents, {
          id: "agents",
          to: "/agents",
          label: "Agents and tokens",
          keys: "G A",
        } satisfies NavLeaf),
        { id: "account", to: "/account", label: "Your account and token", keys: "G S" },
      ],
    },
    {
      id: "integrations",
      title: "Integrations",
      items: [
        ...when(access.readsCatalog, {
          id: "organization",
          to: "/organization",
          label: "Organization",
          keys: "G H",
        } satisfies NavLeaf),
        ...when(access.managesCatalog, {
          id: "connections",
          to: "/connections",
          label: "GitHub connections",
          keys: "G N",
        } satisfies NavLeaf),
        ...when(access.setsSecrets, {
          id: "secrets",
          to: "/secrets",
          label: "Secrets",
          keys: "G K",
        } satisfies NavLeaf),
      ],
    },
    {
      id: "advanced",
      title: "Advanced",
      items: [
        { id: "changes", to: "/changes", label: "Every change", keys: "G C" },
        { id: "graph", to: "/graph", label: "Task graph", keys: "G G" },
        ...when(access.readsLog, {
          id: "log",
          to: "/log",
          label: "Change log",
          keys: "G L",
        } satisfies NavLeaf),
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
  return groups.filter((group) => group.items.length > 0);
}

/** The screen the path belongs to: a task's page is the board's, every page
 * of the hub is Settings'. */
export function currentScreen(pathname: string, access: NavAccess): string {
  const screen = screens(access).find((leaf) =>
    leaf.to === "/" ? pathname === "/" : pathname === leaf.to || pathname.startsWith(`${leaf.to}/`),
  );
  return screen?.id ?? "settings";
}

/** Every page, flat, as the command palette lists them: a hub page carries its group's name. */
export function pages(access: NavAccess): (NavLeaf & { section: string })[] {
  return [
    ...screens(access).map((leaf) => ({ ...leaf, section: "Screens" })),
    { id: "settings", to: "/settings" as const, label: "Settings", section: "Screens" },
    ...settingsGroups(access).flatMap((group) =>
      group.items.map((leaf) => ({
        ...leaf,
        label: `Settings · ${leaf.label}`,
        section: group.title,
      })),
    ),
  ];
}
