/**
 * Signing in through the deployment's identity providers, and staying signed
 * in (see docs/IDENTITY.md).
 *
 * The console sends the browser to `/identity/v1/login/{slug}` with a PKCE
 * challenge; the identity service sends it back to `/auth/callback` with a
 * one-time code, which the console redeems in cookie mode: the access token
 * comes back in the body and is kept in memory, the session token in an
 * HttpOnly cookie scoped to `/identity/v1`. Before the access token expires,
 * and when the page loads, the console trades the cookie for a new one.
 */

import { isSignedIn, setSessionToken, setToken } from "@/api/session";
import type { IdentityProviderSummary } from "@/gen/IdentityProviderSummary";
import type { ListIdentityProvidersResponse } from "@/gen/ListIdentityProvidersResponse";
import type { TokenResponse } from "@/gen/TokenResponse";
import { clearPersistedCaches } from "./persist";

/** Where the identity service sends the browser back to. */
export const CALLBACK_PATH = "/auth/callback";
/** What the console keeps across the trip to the provider. */
const PENDING_KEY = "magentos.sign-in";
/** Asks the identity service for cookie mode. */
const COOKIE_MODE = { "X-Magentos-Session": "cookie" } as const;
/** Renew this long before the access token expires. */
const REFRESH_MARGIN_SECONDS = 30;

interface Pending {
  verifier: string;
  state: string;
}

function base64url(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function random(bytes: number): string {
  return base64url(crypto.getRandomValues(new Uint8Array(bytes)));
}

/** A PKCE verifier and its S256 challenge (RFC 7636). */
export async function pkce(): Promise<{ verifier: string; challenge: string }> {
  const verifier = random(48);
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
  return { verifier, challenge: base64url(new Uint8Array(digest)) };
}

/** The providers people may sign in through; none when sign-in is off or
 * the identity service cannot be reached. */
export async function listProviders(): Promise<IdentityProviderSummary[]> {
  try {
    const response = await fetch("/identity/v1/providers", { credentials: "omit" });
    if (!response.ok) return [];
    return ((await response.json()) as ListIdentityProvidersResponse).providers;
  } catch {
    return [];
  }
}

/** Sends the browser to sign in through `provider`. */
export async function startSignIn(provider: IdentityProviderSummary): Promise<void> {
  const { verifier, challenge } = await pkce();
  const state = random(24);
  sessionStorage.setItem(PENDING_KEY, JSON.stringify({ verifier, state } satisfies Pending));
  const query = new URLSearchParams({
    redirect_uri: `${window.location.origin}${CALLBACK_PATH}`,
    code_challenge: challenge,
    code_challenge_method: "S256",
    state,
  });
  window.location.assign(`/identity/v1/login/${encodeURIComponent(provider.slug)}?${query}`);
}

let refreshTimer: ReturnType<typeof setTimeout> | undefined;
let refreshing: Promise<boolean> | undefined;

function accept(tokens: TokenResponse) {
  setSessionToken(tokens.access_token);
  clearTimeout(refreshTimer);
  const seconds = Math.max(tokens.expires_in - REFRESH_MARGIN_SECONDS, 5);
  refreshTimer = setTimeout(() => void refreshSession(), seconds * 1000);
}

async function tokenRequest(form: Record<string, string>): Promise<Response> {
  return fetch("/identity/v1/token", {
    method: "POST",
    headers: { ...COOKIE_MODE, "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams(form),
    credentials: "same-origin",
  });
}

let completion: { search: string; done: Promise<void> } | undefined;

/** Finishes a sign-in from the callback's query. Throws a message to show.
 * Asked twice for the same query, as React's development mode does, it
 * finishes once. */
export function completeSignIn(search: URLSearchParams): Promise<void> {
  const key = search.toString();
  if (completion?.search !== key) completion = { search: key, done: complete(search) };
  return completion.done;
}

async function complete(search: URLSearchParams): Promise<void> {
  const pending = (() => {
    try {
      const stored = sessionStorage.getItem(PENDING_KEY);
      sessionStorage.removeItem(PENDING_KEY);
      return stored ? (JSON.parse(stored) as Pending) : null;
    } catch {
      return null;
    }
  })();
  const error = search.get("error");
  if (error) throw new Error(search.get("error_description") ?? error);
  const code = search.get("code");
  if (!pending || !code || search.get("state") !== pending.state) {
    throw new Error("This sign-in was not started here, or was finished already. Sign in again.");
  }
  const response = await tokenRequest({
    grant_type: "authorization_code",
    code,
    code_verifier: pending.verifier,
    redirect_uri: `${window.location.origin}${CALLBACK_PATH}`,
  });
  if (!response.ok) throw new Error("The sign-in expired. Sign in again.");
  accept((await response.json()) as TokenResponse);
}

const REFRESH_LOCK = "magentos.session-refresh";

/** Runs `task` while no other tab of this browser refreshes: the tabs share
 * one session cookie, and each refresh replaces it. Taking turns, a tab
 * sends the cookie the previous tab just received. Without Web Locks the
 * task runs at once, and the server's short grace for a replaced token
 * covers the overlap. */
function exclusively<T>(task: () => Promise<T>): Promise<T> {
  const locks = typeof navigator === "undefined" ? undefined : navigator.locks;
  return locks ? locks.request(REFRESH_LOCK, task) : task();
}

/** Trades the session cookie for a new access token. `false` when there is
 * no session, or it ended; one trade runs at a time. */
export function refreshSession(): Promise<boolean> {
  refreshing ??= exclusively(async () => {
    try {
      const response = await tokenRequest({ grant_type: "refresh_token" });
      if (!response.ok) {
        if (isSignedIn()) setToken(null);
        return false;
      }
      accept((await response.json()) as TokenResponse);
      return true;
    } catch {
      return false;
    } finally {
      refreshing = undefined;
    }
  });
  return refreshing;
}

/** Signs out: ends the session at the identity service, then forgets the
 * token. */
export async function signOut(): Promise<void> {
  clearTimeout(refreshTimer);
  if (isSignedIn()) {
    try {
      await fetch("/identity/v1/logout", {
        method: "POST",
        headers: { ...COOKIE_MODE, "Content-Type": "application/x-www-form-urlencoded" },
        credentials: "same-origin",
      });
    } catch {
      // The cookie expires on its own; the token is forgotten either way.
    }
  }
  // What the browser kept of this person's data goes with the session.
  await clearPersistedCaches();
  setToken(null);
}
