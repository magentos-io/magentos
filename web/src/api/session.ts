/**
 * The token the console calls the API with.
 *
 * The API authenticates browsers with a bearer token, like every client. A
 * pasted token is kept in sessionStorage: it goes away with the tab, and the
 * page's Content-Security-Policy lets no script from elsewhere run to read it.
 * A person who signed in through an identity provider has a session instead
 * (see `sign-in.ts`): its access token lives in memory only, and the session
 * token that renews it in an HttpOnly cookie no script can read.
 */

const TOKEN_KEY = "magentos.token";
const PROJECT_KEY = "magentos.project";
const ORGANIZATION_KEY = "magentos.organization";

function read(storage: () => Storage, key: string): string | null {
  try {
    return storage().getItem(key);
  } catch {
    return null;
  }
}

function write(storage: () => Storage, key: string, value: string | null) {
  try {
    if (value === null) storage().removeItem(key);
    else storage().setItem(key, value);
  } catch {
    // Storage blocked: the value lives only as long as the page.
  }
}

const session = () => sessionStorage;
const local = () => localStorage;
let memoryToken: string | null | undefined;
let signedIn = false;
const listeners = new Set<() => void>();

export function getToken(): string | null {
  if (memoryToken === undefined) memoryToken = read(session, TOKEN_KEY);
  return memoryToken;
}

/** Keeps a pasted token, or forgets the token and any session with `null`. */
export function setToken(token: string | null) {
  memoryToken = token;
  signedIn = false;
  write(session, TOKEN_KEY, token);
  for (const listener of listeners) listener();
}

/** Uses the access token of a session, in memory only. */
export function setSessionToken(token: string) {
  const changed = memoryToken !== token;
  memoryToken = token;
  signedIn = true;
  write(session, TOKEN_KEY, null);
  if (changed) for (const listener of listeners) listener();
}

/** Whether the token comes from a session, renewed through its cookie. */
export function isSignedIn(): boolean {
  return signedIn;
}

/** Called when the token changes, such as on sign-out or an expired token. */
export function onTokenChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The project the console is scoped to, remembered per browser. */
export function getStoredProject(): string | null {
  return read(local, PROJECT_KEY);
}

export function setStoredProject(project: string | null) {
  write(local, PROJECT_KEY, project);
}

/** The organization the console shows, or `all` for every project,
 * remembered per browser. */
export function getStoredOrganization(): string | null {
  return read(local, ORGANIZATION_KEY);
}

export function setStoredOrganization(organization: string | null) {
  write(local, ORGANIZATION_KEY, organization);
}

const SETUP_KEY = "magentos.setup";

/** What the setup wizard created so far, kept for this tab across the trip
 * to GitHub and back (see `domain/setup.ts`); null when no setup runs. */
export function getStoredSetup(): string | null {
  return read(session, SETUP_KEY);
}

export function setStoredSetup(progress: string | null) {
  write(session, SETUP_KEY, progress);
}

const OAUTH_RETURN_KEY = "magentos.oauth-return";

/** The screen that sent the browser to GitHub, kept for this tab until the
 * OAuth callback returns to it (see `oauthReturn` in `domain/setup.ts`). */
export function getOAuthReturn(): string | null {
  return read(session, OAUTH_RETURN_KEY);
}

export function setOAuthReturn(path: string | null) {
  write(session, OAUTH_RETURN_KEY, path);
}

const REOPEN_KEY = "magentos.oauth-reopen";

/** Set when a panel with a half-filled form sends the browser to GitHub, so
 * the screen it returns to can open that panel again. Read it, then clear it
 * (`setOAuthReopen(false)`): reading twice must give the same answer. */
export function getOAuthReopen(): boolean {
  return read(session, REOPEN_KEY) === "1";
}

export function setOAuthReopen(reopen: boolean) {
  write(session, REOPEN_KEY, reopen ? "1" : null);
}
