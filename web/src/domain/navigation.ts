/**
 * The console's navigation, by scope: the project shown (its work and its
 * settings), the organization that owns it, and the operations of the
 * deployment. The sidebar draws it and the command palette lists it, so both
 * offer the same pages to the same caller.
 */

export type NavPath =
  | "/"
  | "/tasks"
  | "/changes"
  | "/graph"
  | "/agents"
  | "/runners"
  | "/code"
  | "/connections"
  | "/organization"
  | "/members"
  | "/project"
  | "/secrets"
  | "/log"
  | "/dead-letters"
  | "/shell";

export type NavLeaf = {
  id: string;
  to: NavPath;
  /** A section of the page, without its `#`. */
  hash?: string;
  label: string;
  /** The `g` hotkey, as the sidebar prints it. */
  keys?: string;
};

export type NavItem = NavLeaf & {
  /** The sub-menu: the page's other views, or its sections after the first,
   * which the item itself leads to. */
  children?: NavLeaf[];
};

export type NavSectionId = "project" | "organization" | "operations";

export type NavSection = { id: NavSectionId; title: string; items: NavItem[] };

/** What the caller may open, from `GET /v1/me`. */
export type NavAccess = {
  /** An operator or a user: everything but an agent, which sees its project only. */
  readsCatalog: boolean;
  readsCode: boolean;
  managesCatalog: boolean;
  managesAgents: boolean;
  setsSecrets: boolean;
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

/** The sections the caller may open; a section with nothing to open is left out. */
export function navigation(access: NavAccess): NavSection[] {
  const sections: NavSection[] = [
    {
      id: "project",
      title: "Project",
      items: [
        { id: "overview", to: "/", label: "Overview", keys: "G O" },
        {
          id: "tasks",
          to: "/tasks",
          label: "Tasks",
          keys: "G T",
          children: [{ id: "graph", to: "/graph", label: "Graph", keys: "G G" }],
        },
        { id: "changes", to: "/changes", label: "Changes", keys: "G C" },
        ...when(access.watchesAttempts, {
          id: "runners",
          to: "/runners",
          label: "Runners",
        } satisfies NavItem),
        ...when(access.readsCode, {
          id: "code",
          to: "/code",
          label: "Code",
          keys: "G R",
        } satisfies NavItem),
        ...when(access.managesCatalog, {
          id: "project-settings",
          to: "/project",
          label: "Settings",
          keys: "G P",
          // The item leads to the first section, General.
          children: PROJECT_SETTINGS_SECTIONS.slice(1).map((section) => ({
            id: `project-${section.id}`,
            to: "/project" as const,
            hash: section.id,
            label: section.label,
          })),
        } satisfies NavItem),
      ],
    },
    {
      id: "organization",
      title: "Organization",
      items: [
        ...when(access.readsCatalog, {
          id: "organization-overview",
          to: "/organization",
          label: "Overview",
          keys: "G H",
        } satisfies NavItem),
        ...when(access.readsCatalog, {
          id: "members",
          to: "/members",
          label: "Members & groups",
          keys: "G M",
        } satisfies NavItem),
        // The agent list is the operator's: an agent token reads none of it.
        ...when(access.managesAgents, {
          id: "agents",
          to: "/agents",
          label: "Agents",
          keys: "G A",
        } satisfies NavItem),
        ...when(access.managesCatalog, {
          id: "connections",
          to: "/connections",
          label: "Git connections",
          keys: "G N",
        } satisfies NavItem),
        ...when(access.setsSecrets, {
          id: "secrets",
          to: "/secrets",
          label: "Secrets",
          keys: "G K",
        } satisfies NavItem),
      ],
    },
    {
      id: "operations",
      title: "Operations",
      items: [
        ...when(access.readsLog, {
          id: "log",
          to: "/log",
          label: "Change log",
          keys: "G L",
        } satisfies NavItem),
        ...when(access.retriesDeliveries, {
          id: "dead-letters",
          to: "/dead-letters",
          label: "Dead letters",
          keys: "G D",
        } satisfies NavItem),
        ...when(access.usesShell, {
          id: "shell",
          to: "/shell",
          label: "Shell",
          keys: "G X",
        } satisfies NavItem),
      ],
    },
  ];
  return sections.filter((section) => section.items.length > 0);
}

/** Whether `leaf` is the page shown, by path, and by hash for a section. */
function shows(leaf: NavLeaf, pathname: string, hash: string): boolean {
  const onPage =
    leaf.to === "/" ? pathname === "/" : pathname === leaf.to || pathname.startsWith(`${leaf.to}/`);
  return onPage && (leaf.hash === undefined || leaf.hash === hash);
}

/** Which entry of `item` (itself or one of its sub-menu's) is the page
 * shown, if any: a section the hash names wins over the page it is on. */
export function currentEntry(item: NavItem, pathname: string, hash: string): string | null {
  const child = item.children?.find((leaf) => shows(leaf, pathname, hash));
  if (child) return child.id;
  return shows(item, pathname, hash) ? item.id : null;
}

/** Whether the page shown is `item` or one of its sub-menu's. */
export function holdsCurrent(item: NavItem, pathname: string, hash: string): boolean {
  return currentEntry(item, pathname, hash) !== null;
}

/** Every page of the navigation, flat, as the command palette lists them:
 * a sub-menu's entries carry their parent's name. */
export function pages(sections: readonly NavSection[]): (NavLeaf & { section: string })[] {
  return sections.flatMap((section) =>
    section.items.flatMap((item) => [
      {
        ...item,
        label: `${section.title} · ${item.label}`,
        section: section.title,
      },
      ...(item.children ?? []).map((child) => ({
        ...child,
        label: `${section.title} · ${item.label} · ${child.label}`,
        section: section.title,
      })),
    ]),
  );
}

/** Which sections and sub-menus the operator folded or unfolded, kept
 * between visits; what they never touched follows the defaults. */
export type NavFolding = Record<string, boolean>;

const FOLDING_KEY = "magentos.sidebar";

export function readFolding(storage: Pick<Storage, "getItem"> | undefined): NavFolding {
  try {
    const parsed: unknown = JSON.parse(storage?.getItem(FOLDING_KEY) ?? "{}");
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return {};
    return Object.fromEntries(
      Object.entries(parsed).filter(
        (entry): entry is [string, boolean] => typeof entry[1] === "boolean",
      ),
    );
  } catch {
    return {};
  }
}

export function writeFolding(storage: Pick<Storage, "setItem"> | undefined, folding: NavFolding) {
  try {
    storage?.setItem(FOLDING_KEY, JSON.stringify(folding));
  } catch {
    // A browser that keeps nothing still navigates: the folding lasts the visit.
  }
}

/** A section is open unless folded; a sub-menu opens with its page, or
 * when unfolded. */
export function isOpen(folding: NavFolding, id: string, byDefault: boolean): boolean {
  return folding[id] ?? byDefault;
}
