import { describe, expect, it } from "vitest";
import type { ScopeInstruction } from "@/gen/ScopeInstruction";
import { badgesOf, gauge, instructionProblem, instructionReach, kibibytes } from "./instructions";

const entry = (over: Partial<ScopeInstruction>): ScopeInstruction => ({
  instruction_id: "i",
  name: "style",
  version: 1,
  content_hash: "h",
  scope: "organization",
  scope_id: "org",
  origin: "inherited",
  replaces: null,
  locked: false,
  ...over,
});

describe("instructions", () => {
  it("names where a block comes from, what it replaces, and its lock", () => {
    const names = (_scope: string, id: string) => (id === "p" ? "app" : null);
    expect(badgesOf(entry({ locked: true }), names).map((badge) => badge.label)).toEqual([
      "Inherited from organization",
      "Locked",
    ]);
    expect(
      badgesOf(
        entry({
          origin: "defined_here",
          scope: "repository",
          scope_id: "r",
          replaces: { instruction_id: "j", version: 2, scope: "project", scope_id: "p" },
        }),
        names,
      ).map((badge) => badge.label),
    ).toEqual(["Defined here", "Replaces the one of project app"]);
  });

  it("fills the gauge and says when it is over", () => {
    expect(gauge(0, 100)).toEqual({ share: 0, over: false });
    expect(gauge(50, 100)).toEqual({ share: 0.5, over: false });
    expect(gauge(150, 100)).toEqual({ share: 1, over: true });
    expect(kibibytes(512)).toBe("512 B");
    expect(kibibytes(32 * 1024)).toBe("32 KiB");
    expect(kibibytes(1536)).toBe("1.5 KiB");
  });

  it("checks a new instruction as the API does", () => {
    expect(instructionProblem({ name: "", body: "x" })).toMatch(/needs a name/);
    expect(instructionProblem({ name: "Bad Name", body: "x" })).toMatch(/lowercase/);
    expect(instructionProblem({ name: "style", body: "  " })).toMatch(/needs text/);
    expect(instructionProblem({ name: "style", body: "x".repeat(16 * 1024 + 1) })).toMatch(
      /16 KiB/,
    );
    expect(instructionProblem({ name: "style", body: "Be terse." })).toBeNull();
  });

  it("reaches a node directly, from above, or not at all", () => {
    const project = { scope: "project" as const, scope_id: "p" };
    const held = [{ scope: "organization" as const, scope_id: "org" }, project];
    const place = { organization: "org", project: "p" };
    expect(instructionReach(held, { ...place, scope: "organization", id: "org" })).toBe("direct");
    expect(instructionReach(held, { ...place, scope: "project", id: "q" })).toBe("inherited");
    expect(instructionReach([project], { ...place, scope: "agent", id: "a" })).toBe("inherited");
    expect(instructionReach([project], { ...place, scope: "project", id: "q" })).toBe("none");
  });
});
