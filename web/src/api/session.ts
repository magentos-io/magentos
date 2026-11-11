/**
 * The token the console calls the API with.
 *
 * The API authenticates browsers with a bearer token, like every client. The
 * console keeps it in sessionStorage: it goes away with the tab, and the
 * page's Content-Security-Policy lets no script from elsewhere run to read it.
 */

const TOKEN_KEY = "magentos.token";
const USER_KEY = "magentos.user";
const PROJECT_KEY = "magentos.project";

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
const listeners = new Set<() => void>();

export function getToken(): string | null {
  if (memoryToken === undefined) memoryToken = read(session, TOKEN_KEY);
  return memoryToken;
}

export function setToken(token: string | null) {
  memoryToken = token;
  write(session, TOKEN_KEY, token);
  for (const listener of listeners) listener();
}

/** Called when the token changes, such as on sign-out or an expired token. */
export function onTokenChange(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The user an operator says they act as, sent as `X-Magentos-User`. It is an
 * attribution label for the change log, never an access decision. */
export function getUserLabel(): string | null {
  return read(local, USER_KEY);
}

export function setUserLabel(user: string | null) {
  write(local, USER_KEY, user);
}

/** The project the console is scoped to, remembered per browser. */
export function getStoredProject(): string | null {
  return read(local, PROJECT_KEY);
}

export function setStoredProject(project: string | null) {
  write(local, PROJECT_KEY, project);
}
