/**
 * How one person arranges the console's navigation: which entries sit in the
 * bottom bar, which are hidden, in what order, and which sections are folded.
 * Preferences are only names of entries, so they are checked against the live
 * map every time: an entry the caller can no longer open, or that no longer
 * exists, is dropped without a trace. Pure: storage is `app/prefs-store.ts`.
 */
import type { MapEntry, MapSection, WorkspaceMap } from "./workspace-map";

export type LayoutPrefs = {
  /** Entries in the bottom bar, in order; null until the person chooses. */
  pinned: string[] | null;
  /** Entries left out of the sidebar (the palette still finds them). */
  hidden: string[];
  /** Entry ids in the person's order; an entry not named keeps its place after those that are. */
  order: string[];
  /** Sections folded in the sidebar; null until the person chooses. */
  folded: string[] | null;
};

export const EMPTY_PREFS: LayoutPrefs = { pinned: null, hidden: [], order: [], folded: null };

/** The sections folded until the person opens them: what is looked into now and then. */
export const FOLDED_BY_DEFAULT = ["activity"];

/** The bottom bar's room: four entries, then "More". */
export const BAR_SIZE = 4;

/** These stay: the account is the way back to the settings that undo a bad arrangement. */
const ALWAYS_SHOWN = new Set(["account", "atelier"]);

const strings = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((one): one is string => typeof one === "string") : [];

/** Reads what storage held, whatever it was, into preferences. */
export function parsePrefs(raw: unknown): LayoutPrefs {
  if (typeof raw !== "object" || raw === null) return EMPTY_PREFS;
  const found = raw as Record<string, unknown>;
  return {
    pinned: Array.isArray(found.pinned) ? strings(found.pinned) : null,
    hidden: strings(found.hidden),
    order: strings(found.order),
    folded: Array.isArray(found.folded) ? strings(found.folded) : null,
  };
}

const without = (list: string[], id: string) => list.filter((one) => one !== id);
const toggled = (list: string[], id: string) =>
  list.includes(id) ? without(list, id) : [...list, id];

/** The ids in the bottom bar now: the person's, or the first entries by priority. */
function barIds(map: WorkspaceMap, prefs: LayoutPrefs): string[] {
  const known = new Set(map.entries.map((entry) => entry.id));
  if (prefs.pinned !== null) return prefs.pinned.filter((id) => known.has(id)).slice(0, BAR_SIZE);
  return map.entries
    .filter((entry) => entry.section === "screens")
    .sort((a, b) => a.priority - b.priority)
    .slice(0, BAR_SIZE)
    .map((entry) => entry.id);
}

/** Pins `id` to the bar, or unpins it; the bar holds `BAR_SIZE` and refuses one more. */
export function togglePin(prefs: LayoutPrefs, map: WorkspaceMap, id: string): LayoutPrefs {
  const bar = barIds(map, prefs);
  if (bar.includes(id)) return { ...prefs, pinned: without(bar, id) };
  if (bar.length >= BAR_SIZE) return prefs;
  return { ...prefs, pinned: [...bar, id] };
}

/** Hides `id` from the sidebar, or shows it again; a few entries cannot be hidden. */
export function toggleHidden(prefs: LayoutPrefs, id: string): LayoutPrefs {
  if (ALWAYS_SHOWN.has(id)) return prefs;
  return { ...prefs, hidden: toggled(prefs.hidden, id) };
}

/** Folds or opens a section. */
export function toggleFolded(prefs: LayoutPrefs, id: string): LayoutPrefs {
  return { ...prefs, folded: toggled(prefs.folded ?? FOLDED_BY_DEFAULT, id) };
}

export function isFolded(prefs: LayoutPrefs, id: string): boolean {
  return (prefs.folded ?? FOLDED_BY_DEFAULT).includes(id);
}

/** Moves `id` one place up (-1) or down (1) among its section's entries. */
export function move(
  prefs: LayoutPrefs,
  map: WorkspaceMap,
  id: string,
  direction: -1 | 1,
): LayoutPrefs {
  const section = map.sections.find((candidate) => candidate.entries.some((e) => e.id === id));
  if (!section) return prefs;
  const ids = arrange(map, prefs)
    .sections.find((s) => s.id === section.id)
    ?.all.map((e) => e.id);
  if (!ids) return prefs;
  const from = ids.indexOf(id);
  const to = from + direction;
  if (from < 0 || to < 0 || to >= ids.length) return prefs;
  const next = [...ids];
  next.splice(to, 0, ...next.splice(from, 1));
  // Keep the order of the other sections; this one's is now the person's.
  const others = prefs.order.filter((one) => !ids.includes(one));
  return { ...prefs, order: [...others, ...next] };
}

export type ArrangedSection = MapSection & {
  /** Every entry of the section in the person's order, hidden ones too: the editor lists them. */
  all: MapEntry[];
};

export type Arrangement = {
  /** The entries of the bottom bar, in order. */
  bar: MapEntry[];
  /** Every section, entries ordered and hidden ones left out of `entries`; the sidebar skips a section left empty, the editor does not. */
  sections: ArrangedSection[];
};

/** The map as this person arranged it. */
export function arrange(map: WorkspaceMap, prefs: LayoutPrefs): Arrangement {
  const rank = (id: string) => {
    const at = prefs.order.indexOf(id);
    return at < 0 ? Number.MAX_SAFE_INTEGER : at;
  };
  const sections = map.sections.map((section) => {
    // `sort` is stable: entries the person never placed keep the manifests' order.
    const all = [...section.entries].sort((a, b) => rank(a.id) - rank(b.id));
    return {
      ...section,
      all,
      entries: all.filter((entry) => !prefs.hidden.includes(entry.id)),
    };
  });
  const byId = new Map(map.entries.map((entry) => [entry.id, entry]));
  const bar = barIds(map, prefs).flatMap((id) => {
    const entry = byId.get(id);
    return entry ? [entry] : [];
  });
  return { bar, sections };
}
