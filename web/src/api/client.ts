/**
 * Typed calls to the Magentos REST API.
 *
 * Every rule lives in the API; the console only asks and renders. Failures
 * arrive as the API's error envelope and become an `ApiError` with the same
 * `code`, so screens decide on codes, never on messages.
 */
import { getToken, isSignedIn, setToken } from "./session";
import { refreshSession } from "./sign-in";

/** Codes the API answers with, plus `API_UNREACHABLE`, which this client adds. */
export type ErrorCode =
  | "VALIDATION_FAILED"
  | "UNAUTHENTICATED"
  | "FORBIDDEN"
  | "NOT_FOUND"
  | "CONFLICT"
  | "STALE_LEASE"
  | "IDEMPOTENCY_KEY_REUSED"
  | "UNSUPPORTED_OPERATION"
  | "PROVIDER_ERROR"
  | "PROVIDER_RATE_LIMITED"
  | "INTERNAL_ERROR"
  | "API_UNREACHABLE";

export class ApiError extends Error {
  readonly code: ErrorCode | (string & {});
  readonly retryable: boolean;
  readonly status: number | null;
  /** Key of the failed mutation: retry with it when the outcome is unknown. */
  readonly idempotencyKey: string | null;

  constructor(
    code: string,
    message: string,
    retryable: boolean,
    status: number | null,
    idempotencyKey: string | null,
  ) {
    super(message);
    this.name = "ApiError";
    this.code = code;
    this.retryable = retryable;
    this.status = status;
    this.idempotencyKey = idempotencyKey;
  }
}

export type Query = Record<string, string | number | boolean | null | undefined>;

export type RequestOptions = {
  query?: Query;
  body?: unknown;
  /** Required on every mutation; reuse it to retry the same intent. */
  idempotencyKey?: string;
  signal?: AbortSignal;
  /** Set on the one retry after a session's access token was renewed. */
  renewed?: boolean;
};

/** The longest key also sent as `X-Request-Id`, so the change log's
 * `request_id` names the user action; magentos-client uses the same rule. */
const MAX_REQUEST_ID_LENGTH = 128;

export function buildUrl(path: string, query?: Query): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query ?? {})) {
    if (value !== undefined && value !== null && value !== "") params.set(key, String(value));
  }
  const search = params.toString();
  return search ? `${path}?${search}` : path;
}

/** Who acts is the token's holder: no header names a user. */
export function buildHeaders(options: RequestOptions, token: string | null): Headers {
  const headers = new Headers({ Accept: "application/json" });
  if (token) headers.set("Authorization", `Bearer ${token}`);
  if (options.body !== undefined) headers.set("Content-Type", "application/json");
  if (options.idempotencyKey) {
    headers.set("Idempotency-Key", options.idempotencyKey);
    if (options.idempotencyKey.length <= MAX_REQUEST_ID_LENGTH) {
      headers.set("X-Request-Id", options.idempotencyKey);
    }
  }
  return headers;
}

/** Turns an answer that is not a success into an `ApiError`. */
export async function decodeError(
  response: Response,
  idempotencyKey: string | null,
): Promise<ApiError> {
  let body: unknown = null;
  try {
    body = await response.json();
  } catch {
    // Not JSON: a proxy, or the console's own 404.
  }
  if (
    body &&
    typeof body === "object" &&
    "code" in body &&
    "message" in body &&
    typeof body.code === "string" &&
    typeof body.message === "string"
  ) {
    const retryable = "retryable" in body && body.retryable === true;
    return new ApiError(body.code, body.message, retryable, response.status, idempotencyKey);
  }
  return new ApiError(
    "INTERNAL_ERROR",
    `the Magentos API answered ${response.status} without an error envelope`,
    response.status >= 500 || response.status === 429,
    response.status,
    idempotencyKey,
  );
}

export async function request<T>(
  method: string,
  path: string,
  options: RequestOptions = {},
): Promise<T> {
  const token = getToken();
  const key = options.idempotencyKey ?? null;
  let response: Response;
  try {
    response = await fetch(buildUrl(path, options.query), {
      method,
      headers: buildHeaders(options, token),
      body: options.body === undefined ? undefined : JSON.stringify(options.body),
      signal: options.signal,
      credentials: "omit",
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    // The outcome of a mutation is unknown: retrying with `key` is safe.
    throw new ApiError("API_UNREACHABLE", "the Magentos API could not be reached", true, null, key);
  }
  if (!response.ok) {
    const error = await decodeError(response, key);
    // The token was revoked or expired: a session renews it once, anything
    // else goes back to sign-in.
    if (error.code === "UNAUTHENTICATED" && token !== null && token === getToken()) {
      if (isSignedIn() && !options.renewed && (await refreshSession())) {
        return request<T>(method, path, { ...options, renewed: true });
      }
      setToken(null);
    }
    throw error;
  }
  if (response.status === 204) return undefined as T;
  return (await response.json()) as T;
}

export const api = {
  get: <T>(path: string, query?: Query, signal?: AbortSignal) =>
    request<T>("GET", path, { query, signal }),
  post: <T>(path: string, body: unknown, idempotencyKey: string) =>
    request<T>("POST", path, { body, idempotencyKey }),
  put: <T>(path: string, body: unknown, idempotencyKey: string) =>
    request<T>("PUT", path, { body, idempotencyKey }),
  patch: <T>(path: string, body: unknown, idempotencyKey: string) =>
    request<T>("PATCH", path, { body, idempotencyKey }),
  delete: <T>(path: string, idempotencyKey: string, query?: Query) =>
    request<T>("DELETE", path, { idempotencyKey, query }),
};

/** One line for a failure, with the next step its code suggests. */
export function describeError(error: unknown): string {
  if (!(error instanceof ApiError)) return error instanceof Error ? error.message : String(error);
  const next: Partial<Record<string, string>> = {
    STALE_LEASE: "Someone claimed the task since this page loaded; nothing was changed.",
    API_UNREACHABLE: "The outcome is unknown; retrying repeats the same request safely.",
    FORBIDDEN: "This token may not do that.",
    UNAUTHENTICATED: "Sign in again.",
  };
  const hint = next[error.code];
  return hint ? `${error.message}. ${hint}` : error.message;
}
