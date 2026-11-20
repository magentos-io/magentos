import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getToken, isSignedIn, setToken } from "./session";
import { completeSignIn, pkce, refreshSession } from "./sign-in";

function memoryStorage(): Storage {
  const values = new Map<string, string>();
  return {
    get length() {
      return values.size;
    },
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => [...values.keys()][index] ?? null,
    removeItem: (key) => void values.delete(key),
    setItem: (key, value) => void values.set(key, value),
  };
}

const tokens = (access: string) =>
  new Response(JSON.stringify({ access_token: access, token_type: "Bearer", expires_in: 300 }), {
    status: 200,
  });

describe("sign-in", () => {
  beforeEach(() => {
    vi.stubGlobal("sessionStorage", memoryStorage());
    vi.stubGlobal("localStorage", memoryStorage());
    vi.stubGlobal("window", { location: { origin: "http://127.0.0.1:8080" } });
    setToken(null);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("derives the S256 challenge of a fresh verifier", async () => {
    const { verifier, challenge } = await pkce();
    expect(verifier).toMatch(/^[A-Za-z0-9_-]{64}$/);
    expect(challenge).toMatch(/^[A-Za-z0-9_-]{43}$/);
    const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
    const expected = btoa(String.fromCharCode(...new Uint8Array(digest)))
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
    expect(challenge).toBe(expected);
  });

  it("redeems the code in cookie mode, once, and keeps the access token in memory", async () => {
    sessionStorage.setItem(
      "magentos.sign-in",
      JSON.stringify({ verifier: "the-verifier", state: "the-state" }),
    );
    const fetch = vi.fn().mockResolvedValue(tokens("access-1"));
    vi.stubGlobal("fetch", fetch);
    const search = new URLSearchParams({ code: "mic_code", state: "the-state" });

    await Promise.all([completeSignIn(search), completeSignIn(search)]);

    expect(fetch).toHaveBeenCalledTimes(1);
    const [url, init] = fetch.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/identity/v1/token");
    expect(init.headers).toMatchObject({ "X-Magentos-Session": "cookie" });
    expect(init.credentials).toBe("same-origin");
    const form = init.body as URLSearchParams;
    expect(form.get("grant_type")).toBe("authorization_code");
    expect(form.get("code_verifier")).toBe("the-verifier");
    expect(form.get("redirect_uri")).toBe("http://127.0.0.1:8080/auth/callback");
    expect(getToken()).toBe("access-1");
    expect(isSignedIn()).toBe(true);
    expect(sessionStorage.getItem("magentos.token")).toBeNull();
  });

  it("refuses a callback this tab did not start", async () => {
    sessionStorage.setItem("magentos.sign-in", JSON.stringify({ verifier: "v", state: "mine" }));
    vi.stubGlobal("fetch", vi.fn());

    await expect(
      completeSignIn(new URLSearchParams({ code: "mic_x", state: "theirs" })),
    ).rejects.toThrow("not started here");
    expect(fetch).not.toHaveBeenCalled();
    await expect(
      completeSignIn(
        new URLSearchParams({ error: "access_denied", error_description: "no invitation" }),
      ),
    ).rejects.toThrow("no invitation");
  });

  it("forgets a session the identity service ended", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(tokens("access-2")));
    expect(await refreshSession()).toBe(true);
    expect(getToken()).toBe("access-2");

    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(new Response("{}", { status: 400 })));
    expect(await refreshSession()).toBe(false);
    expect(getToken()).toBeNull();
    expect(isSignedIn()).toBe(false);
  });
});
