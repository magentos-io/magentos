/** Whether this browser may notify the operator while the tab is hidden: opt-in, kept per browser. */
import { useSyncExternalStore } from "react";

const KEY = "magentos.notify";
const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

/** Whether the browser can show notifications at all. */
export const canNotify = () => typeof Notification !== "undefined";

/** Turns notifications on, asking the browser's permission first; returns whether they are on. */
export async function enableNotifications(): Promise<boolean> {
  if (!canNotify()) return false;
  const permission =
    Notification.permission === "default"
      ? await Notification.requestPermission()
      : Notification.permission;
  const on = permission === "granted";
  setNotify(on);
  return on;
}

export function setNotify(on: boolean) {
  try {
    localStorage.setItem(KEY, on ? "1" : "0");
  } catch {
    // Private mode: the choice lasts until the page reloads.
  }
  for (const listener of listeners) listener();
}

/** Whether to notify: chosen, and still permitted by the browser. */
export function notifyWanted(): boolean {
  return canNotify() && Notification.permission === "granted" && read();
}

export function useNotifyPref(): boolean {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, notifyWanted);
}
