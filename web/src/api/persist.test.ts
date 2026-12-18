import { describe, expect, it } from "vitest";
import { cacheKeyFor, mayPersist, userOf } from "./persist";

const token = (claims: object) => {
  const part = (value: object) =>
    btoa(JSON.stringify(value)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  return `${part({ alg: "EdDSA" })}.${part(claims)}.signature`;
};

describe("mayPersist", () => {
  it("keeps the caller, the projects and the lists of a project", () => {
    expect(mayPersist(["me"])).toBe(true);
    expect(mayPersist(["projects"])).toBe(true);
    expect(mayPersist(["organizations"])).toBe(true);
    expect(mayPersist(["tasks", "p1"])).toBe(true);
    expect(mayPersist(["changes", "p1"])).toBe(true);
    expect(mayPersist(["agents", "p1"])).toBe(true);
    expect(mayPersist(["repositories", "p1"])).toBe(true);
  });

  it("never writes tokens, secrets, drains or what a screen reads in depth", () => {
    expect(mayPersist(["agents", "tokens", "a1"])).toBe(false);
    expect(mayPersist(["agents", "drains"])).toBe(false);
    expect(mayPersist(["agents", "runner-hosts"])).toBe(false);
    expect(mayPersist(["secrets", "projects", "p1"])).toBe(false);
    expect(mayPersist(["task", "t1"])).toBe(false);
    expect(mayPersist(["tasks", "task", "t1"])).toBe(false);
    expect(mayPersist(["diff", "c1"])).toBe(false);
    expect(mayPersist(["code", "r", "main", "file", "a.rs"])).toBe(false);
    expect(mayPersist(["attempt-messages", "t1"])).toBe(false);
    expect(mayPersist(["logs", {}])).toBe(false);
    expect(mayPersist(["tasks"])).toBe(false);
    expect(mayPersist([])).toBe(false);
  });
});

describe("userOf", () => {
  it("reads the subject of a token", () => {
    expect(userOf(token({ sub: "mrn:io.magentos:user:0198" }))).toBe("mrn:io.magentos:user:0198");
  });

  it("knows nobody in anything else", () => {
    expect(userOf(null)).toBeNull();
    expect(userOf("demo")).toBeNull();
    expect(userOf("a.b.c")).toBeNull();
    expect(userOf(token({ name: "x" }))).toBeNull();
  });
});

describe("cacheKeyFor", () => {
  it("keeps users and origins apart", () => {
    expect(cacheKeyFor("a", "https://one")).not.toBe(cacheKeyFor("b", "https://one"));
    expect(cacheKeyFor("a", "https://one")).not.toBe(cacheKeyFor("a", "https://two"));
  });
});
