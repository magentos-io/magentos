/**
 * The organization and project the address names, as ids. The router writes
 * it when it reads an address (and when the caller picks another project), the
 * workspace reads it to choose what to show, and the router's output side reads
 * it to put the scope into the links it builds. One place, so the address and
 * the selection cannot drift apart.
 */
import { useSyncExternalStore } from "react";
import type { ScopeNames } from "@/domain/workspace-map";

let current: ScopeNames = {};
const listeners = new Set<(source: ScopeSource) => void>();

/** Who changed the scope: the address (a link, back) or the caller's own pick. */
export type ScopeSource = "address" | "selection";

export function getUrlScope(): ScopeNames {
  return current;
}

/** Sets the scope; says nothing when nothing changed. Missing names keep their value. */
export function setUrlScope(next: ScopeNames, source: ScopeSource) {
  const merged = { ...current, ...definedOnly(next) };
  if (merged.org === current.org && merged.project === current.project) return;
  current = merged;
  for (const listener of listeners) listener(source);
}

/** Forgets the scope, for sign-out and tests. */
export function clearUrlScope() {
  current = {};
}

function definedOnly(scope: ScopeNames): ScopeNames {
  const out: ScopeNames = {};
  if (scope.org !== undefined) out.org = scope.org;
  if (scope.project !== undefined) out.project = scope.project;
  return out;
}

export function onUrlScopeChange(listener: (source: ScopeSource) => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The scope the address names, re-rendering when it changes. */
export function useUrlScope(): ScopeNames {
  return useSyncExternalStore(
    (notify) => onUrlScopeChange(() => notify()),
    getUrlScope,
  );
}
