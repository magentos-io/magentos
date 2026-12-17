/**
 * The workspace map: what the console offers a caller, and where.
 *
 * Every feature describes itself in one manifest (its entry, its tabs, what it
 * needs, the paths it used to live at). `buildMap` turns the manifests and what
 * the caller may do into everything the shell draws: the sidebar's sections,
 * the bottom bar's items, the command palette's pages, the tabs under a title.
 * `hrefOf` and `locate` are the only code that knows what a URL looks like:
 *
 *   /o/<org>/p/<project>/<entry>[/<tab>[/<rest>]]   a page of a project
 *   /o/<org>/<entry>[/<tab>[/<rest>]]               a page of an organization
 *   /account                                        a page of no scope
 *
 * So the sidebar, the tabs, the palette, the breadcrumb and the router cannot
 * disagree about a path. Pure: no React, no storage.
 */

/** What the caller may do, as the workspace answers it. */
export type WorkspaceAccess = {
  can: (capability: string) => boolean;
  offers: (operation: string) => boolean;
};

export type Needs = (access: WorkspaceAccess) => boolean;

/** Where a page lives: in a project, in an organization, or nowhere in particular. */
export type PageScope = "project" | "organization" | "none";

/** The groups of the sidebar, in the order they are drawn. */
export type SectionId = "screens" | "project" | "organization" | "activity" | "account";

const SECTIONS: { id: SectionId; title: string }[] = [
  { id: "screens", title: "Screens" },
  { id: "project", title: "Project" },
  { id: "organization", title: "Organization" },
  { id: "activity", title: "Activity" },
  { id: "account", title: "Account" },
];

export type TabManifest = {
  /** The tab's own segment, under its entry's. */
  segment: string;
  label: string;
  /** The `g` hotkey, as the palette prints it. */
  keys?: string;
  needs?: Needs;
  /** The flat path the page lived at before the map, so old links still work. */
  legacy?: string;
};

/** One feature's place in the console. */
export type Manifest = {
  id: string;
  /** The entry's segment; empty for the screen at the root of a project. */
  segment: string;
  label: string;
  section: SectionId;
  scope: PageScope;
  keys?: string;
  /** Lower comes first when space is short, as in a bottom bar. */
  priority?: number;
  needs?: Needs;
  /** The pages of the entry, when it has several; its own `segment` is then only a folder. */
  tabs?: TabManifest[];
  legacy?: string;
};

/** One page the caller may open. */
export type MapPage = {
  entryId: string;
  /** The path below the scope, e.g. `agents/capacity`. */
  path: string;
  scope: PageScope;
  /** The entry's label, then the tab's if the entry has tabs. */
  label: string;
  /** The tab's own label, if the entry has tabs. */
  tabLabel?: string;
  keys?: string;
};

/** One entry the caller may open. */
export type MapEntry = {
  id: string;
  label: string;
  section: SectionId;
  scope: PageScope;
  keys?: string;
  priority: number;
  /** The entry's pages, the first being where the entry leads. */
  pages: MapPage[];
  /** The pages to show as tabs: empty when the entry has one page left. */
  tabs: MapPage[];
};

export type MapSection = { id: SectionId; title: string; entries: MapEntry[] };

export type WorkspaceMap = {
  entries: MapEntry[];
  /** The sections with something in them, in order. */
  sections: MapSection[];
  /** Every page, flat, in the order of the sidebar. */
  pages: MapPage[];
};

const open = (needs: Needs | undefined, access: WorkspaceAccess) => needs?.(access) ?? true;

const join = (...parts: string[]) => parts.filter((part) => part !== "").join("/");

/** The map of what `access` may open, from the manifests of every feature. */
export function buildMap(manifests: readonly Manifest[], access: WorkspaceAccess): WorkspaceMap {
  assertDistinct(manifests);
  const entries: MapEntry[] = [];
  for (const manifest of manifests) {
    if (!open(manifest.needs, access)) continue;
    const base = { entryId: manifest.id, scope: manifest.scope };
    const pages: MapPage[] = manifest.tabs
      ? manifest.tabs
          .filter((tab) => open(tab.needs, access))
          .map((tab) => ({
            ...base,
            path: join(manifest.segment, tab.segment),
            label: `${manifest.label} · ${tab.label}`,
            tabLabel: tab.label,
            keys: tab.keys,
          }))
      : [{ ...base, path: manifest.segment, label: manifest.label, keys: manifest.keys }];
    if (pages.length === 0) continue;
    entries.push({
      id: manifest.id,
      label: manifest.label,
      section: manifest.section,
      scope: manifest.scope,
      keys: manifest.keys ?? pages[0]?.keys,
      priority: manifest.priority ?? entries.length,
      pages,
      tabs: manifest.tabs && pages.length > 1 ? pages : [],
    });
  }
  const sections = SECTIONS.map((section) => ({
    ...section,
    entries: entries.filter((entry) => entry.section === section.id),
  })).filter((section) => section.entries.length > 0);
  return { entries, sections, pages: sections.flatMap((s) => s.entries.flatMap((e) => e.pages)) };
}

/** Two features at one path would make a link ambiguous: refuse it at build time. */
function assertDistinct(manifests: readonly Manifest[]) {
  const seen = new Map<string, string>();
  for (const manifest of manifests) {
    const paths = manifest.tabs
      ? manifest.tabs.map((tab) => join(manifest.segment, tab.segment))
      : [manifest.segment];
    for (const path of paths) {
      const other = seen.get(path);
      if (other !== undefined) {
        throw new Error(
          `workspace map: "${path || "/"}" is claimed by ${other} and ${manifest.id}`,
        );
      }
      seen.set(path, manifest.id);
    }
  }
}

/** The organization and project a page is shown in. */
export type ScopeNames = { org?: string; project?: string };

/**
 * The URL of `page` in `scope`, or null when the scope lacks what the page
 * needs (a project page without a project). Names are escaped.
 */
export function hrefOf(page: MapPage, scope: ScopeNames): string | null {
  const encode = encodeURIComponent;
  switch (page.scope) {
    case "none":
      return `/${page.path}`;
    case "organization":
      return scope.org === undefined ? null : `/${join("o", encode(scope.org), page.path)}`;
    case "project":
      return scope.org === undefined || scope.project === undefined
        ? null
        : `/${join("o", encode(scope.org), "p", encode(scope.project), page.path)}`;
  }
}

/** Where a URL points to, in the map. */
export type Located = {
  scope: ScopeNames;
  entry: MapEntry;
  section: MapSection;
  page: MapPage;
  /** What follows the page's path: a task's id, for example. */
  rest: string;
};

function decode(segment: string | undefined): string | null {
  if (segment === undefined || segment === "") return null;
  try {
    return decodeURIComponent(segment);
  } catch {
    return null;
  }
}

/** Splits a pathname into its scope and the path below it. */
function split(pathname: string): { scope: ScopeNames; below: string[]; shape: PageScope } | null {
  const segments = pathname.split("/").filter((segment) => segment !== "");
  if (segments[0] !== "o") return { scope: {}, below: segments, shape: "none" };
  const org = decode(segments[1]);
  if (org === null) return null;
  if (segments[2] === "p") {
    const project = decode(segments[3]);
    if (project === null) return null;
    return { scope: { org, project }, below: segments.slice(4), shape: "project" };
  }
  return { scope: { org }, below: segments.slice(2), shape: "organization" };
}

/** The page a pathname belongs to, among the pages the caller may open. */
export function locate(pathname: string, map: WorkspaceMap): Located | null {
  const parts = split(pathname);
  if (parts === null) return null;
  let best: { page: MapPage; length: number } | null = null;
  for (const page of map.pages) {
    if (page.scope !== parts.shape) continue;
    const own = page.path === "" ? [] : page.path.split("/");
    const under = own.every((segment, index) => parts.below[index] === segment);
    // The root screen is the root only: it owns no deeper path.
    const fits = own.length === 0 ? parts.below.length === 0 : under;
    if (fits && (best === null || own.length > best.length)) best = { page, length: own.length };
  }
  if (best === null) return null;
  const entry = map.entries.find((candidate) => candidate.id === best.page.entryId);
  const section = map.sections.find((candidate) => candidate.id === entry?.section);
  if (!entry || !section) return null;
  return {
    scope: parts.scope,
    entry,
    section,
    page: best.page,
    rest: parts.below.slice(best.length).join("/"),
  };
}

/** Where an old flat path now lives, below the scope; null for a path that never was. */
export function legacyTarget(
  pathname: string,
  manifests: readonly Manifest[],
): { path: string; rest: string } | null {
  const trimmed = pathname.replace(/\/+$/, "") || "/";
  const candidates: { legacy: string; path: string }[] = [];
  for (const manifest of manifests) {
    if (manifest.legacy !== undefined) {
      candidates.push({ legacy: manifest.legacy, path: manifest.segment });
    }
    for (const tab of manifest.tabs ?? []) {
      if (tab.legacy !== undefined) {
        candidates.push({ legacy: tab.legacy, path: join(manifest.segment, tab.segment) });
      }
    }
  }
  // The longest old path that owns the pathname wins.
  const owner = candidates
    .filter(({ legacy }) => trimmed === legacy || trimmed.startsWith(`${legacy}/`))
    .sort((a, b) => b.legacy.length - a.legacy.length)[0];
  if (owner === undefined) return null;
  return { path: owner.path, rest: trimmed.slice(owner.legacy.length).replace(/^\//, "") };
}
