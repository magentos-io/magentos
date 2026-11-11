import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, buildHeaders, buildUrl, decodeError, isAgentToken, request } from "./client";
import { newIdempotencyKey, uuid } from "./idempotency";

const OPERATOR = "operator-token-0123456789abcdef0123";
const AGENT = "mag_Ab3dE5g7_0123456789abcdefghijklmnopqrstuv";

describe("buildUrl", () => {
  it("drops empty filters and encodes the rest", () => {
    expect(buildUrl("/v1/tasks", { project_id: "p", status: undefined, tag: "", q: "a b" })).toBe(
      "/v1/tasks?project_id=p&q=a+b",
    );
    expect(buildUrl("/v1/me")).toBe("/v1/me");
  });
});

describe("buildHeaders", () => {
  it("sends the key as Idempotency-Key and, when short enough, as X-Request-Id", () => {
    const key = newIdempotencyKey("io.magentos.task.release");
    const headers = buildHeaders({ idempotencyKey: key, body: {} }, OPERATOR, null);

    expect(headers.get("Authorization")).toBe(`Bearer ${OPERATOR}`);
    expect(headers.get("Idempotency-Key")).toBe(key);
    expect(headers.get("X-Request-Id")).toBe(key);
    expect(headers.get("Content-Type")).toBe("application/json");
  });

  it("keeps a key over 128 characters out of X-Request-Id", () => {
    const key = "k".repeat(129);
    const headers = buildHeaders({ idempotencyKey: key }, OPERATOR, null);

    expect(headers.get("Idempotency-Key")).toBe(key);
    expect(headers.has("X-Request-Id")).toBe(false);
  });

  it("labels only the operator's requests with the user", () => {
    const user = "6c1f0000-0000-4000-8000-000000000000";

    expect(buildHeaders({}, OPERATOR, user).get("X-Magentos-User")).toBe(user);
    // The API refuses an agent token that sends the header.
    expect(buildHeaders({}, AGENT, user).has("X-Magentos-User")).toBe(false);
    expect(isAgentToken(AGENT)).toBe(true);
  });
});

describe("decodeError", () => {
  it("keeps the code and retryability of the error envelope", async () => {
    const response = new Response(
      JSON.stringify({
        code: "STALE_LEASE",
        message: "the lease epoch is stale",
        retryable: false,
      }),
      { status: 409 },
    );

    const error = await decodeError(response, "key-1");

    expect(error).toMatchObject({
      code: "STALE_LEASE",
      status: 409,
      retryable: false,
      idempotencyKey: "key-1",
    });
  });

  it("reads an answer without an envelope as an internal error, retryable on 5xx", async () => {
    const error = await decodeError(
      new Response("<html>bad gateway</html>", { status: 502 }),
      null,
    );

    expect(error.code).toBe("INTERNAL_ERROR");
    expect(error.retryable).toBe(true);
  });
});

describe("request", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("reports an unreachable API as retryable, with the key to retry under", async () => {
    vi.stubGlobal("sessionStorage", undefined);
    vi.stubGlobal("localStorage", undefined);
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new TypeError("Failed to fetch")));

    const failure = request("POST", "/v1/tasks/t/release", { body: {}, idempotencyKey: "key-2" });

    await expect(failure).rejects.toBeInstanceOf(ApiError);
    await expect(failure).rejects.toMatchObject({
      code: "API_UNREACHABLE",
      retryable: true,
      idempotencyKey: "key-2",
    });
  });
});

describe("idempotency keys", () => {
  it("name the surface and the operation, and differ per attempt", () => {
    const first = newIdempotencyKey("io.magentos.task.release");
    const second = newIdempotencyKey("io.magentos.task.release");

    expect(first).toMatch(/^web-io\.magentos\.task\.release-[0-9a-f-]{36}$/);
    expect(first).not.toBe(second);
  });

  it("are UUID v4 even where crypto.randomUUID is missing, as on plain HTTP", () => {
    const original = crypto.randomUUID;
    Object.defineProperty(crypto, "randomUUID", { value: undefined, configurable: true });
    try {
      expect(uuid()).toMatch(
        /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
      );
    } finally {
      Object.defineProperty(crypto, "randomUUID", { value: original, configurable: true });
    }
  });
});
