/**
 * Where a person's navigation preferences are kept. The seam is `PrefsStore`:
 * the first adapter keeps them in this browser, a later one can sync them with
 * the account without a screen noticing. Reads are synchronous, so the
 * navigation never flashes its defaults on a reload.
 */
import { useCallback, useSyncExternalStore } from "react";
import { EMPTY_PREFS, type LayoutPrefs, parsePrefs } from "@/domain/layout-prefs";

export type PrefsStore = {
  get: () => LayoutPrefs;
  set: (next: LayoutPrefs) => void;
  subscribe: (listener: () => void) => () => void;
};

const KEY = "magentos.layout";
/** What the sidebar kept before the preferences: the folded sections. */
const OLD_FOLDED_KEY = "magentos.nav.folded";

function readBrowser(): LayoutPrefs {
  try {
    const stored = localStorage.getItem(KEY);
    if (stored) return parsePrefs(JSON.parse(stored));
    const folded = localStorage.getItem(OLD_FOLDED_KEY);
    if (folded) return parsePrefs({ folded: JSON.parse(folded) });
  } catch {
    // Private mode or damaged data: start from the defaults.
  }
  return EMPTY_PREFS;
}

/** The preferences of this browser. */
export function browserPrefsStore(): PrefsStore {
  let current = readBrowser();
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    set: (next) => {
      current = next;
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {
        // Private mode: the choice lasts until the page reloads.
      }
      for (const listener of listeners) listener();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

export const prefsStore: PrefsStore = browserPrefsStore();

/** The preferences, and the way to change them. */
export function useLayoutPrefs(
  store: PrefsStore = prefsStore,
): [LayoutPrefs, (update: (prefs: LayoutPrefs) => LayoutPrefs) => void] {
  const prefs = useSyncExternalStore(store.subscribe, store.get);
  const change = useCallback(
    (update: (prefs: LayoutPrefs) => LayoutPrefs) => store.set(update(store.get())),
    [store],
  );
  return [prefs, change];
}
