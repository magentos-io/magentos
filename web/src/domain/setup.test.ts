import { describe, expect, it } from "vitest";
import {
  approvalHint,
  NO_PROGRESS,
  nameProblem,
  oauthReturn,
  parseProgress,
  returnsToSetup,
  SETUP_DONE,
  setupCommand,
  setupTree,
} from "./setup";

describe("parseProgress", () => {
  it("starts over on nothing, junk, or a non-object", () => {
    expect(parseProgress(null)).toEqual(NO_PROGRESS);
    expect(parseProgress("{nope")).toEqual(NO_PROGRESS);
    expect(parseProgress("42")).toEqual(NO_PROGRESS);
  });

  it("resumes what was created", () => {
    const stored = JSON.stringify({
      step: 3,
      organizationId: "o1",
      projectId: "p1",
      skippedConnection: true,
      awaitingGithub: true,
    });
    expect(parseProgress(stored)).toEqual({
      step: 3,
      organizationId: "o1",
      projectId: "p1",
      skippedConnection: true,
      awaitingGithub: true,
    });
  });

  it("returns from GitHub only to a wizard that sent the browser there", () => {
    expect(returnsToSetup(null)).toBe(false);
    expect(returnsToSetup(JSON.stringify({ step: 1, organizationId: "o1" }))).toBe(false);
    expect(
      returnsToSetup(JSON.stringify({ step: 1, organizationId: "o1", awaitingGithub: true })),
    ).toBe(true);
    expect(returnsToSetup(JSON.stringify({ step: 1, awaitingGithub: true }))).toBe(false);
  });

  it("never resumes past what exists", () => {
    expect(parseProgress(JSON.stringify({ step: 3 })).step).toBe(0);
    expect(parseProgress(JSON.stringify({ step: 3, organizationId: "o1" })).step).toBe(2);
    expect(parseProgress(JSON.stringify({ step: -1, organizationId: "o1" })).step).toBe(0);
    expect(
      parseProgress(JSON.stringify({ step: 99, organizationId: "o1", projectId: "p1" })).step,
    ).toBe(SETUP_DONE);
  });

  it("drops a project whose organization is unknown", () => {
    expect(parseProgress(JSON.stringify({ step: 3, projectId: "p1" }))).toEqual(NO_PROGRESS);
  });
});

describe("nameProblem", () => {
  it("accepts a printable name", () => {
    expect(nameProblem("  Acme Engineering ", "organization")).toBeNull();
  });

  it("rejects an empty, overlong, or control-laden name", () => {
    expect(nameProblem("  ", "project")).toBe("Name the project.");
    expect(nameProblem("x".repeat(201), "organization")).toBe("At most 200 characters.");
    expect(nameProblem("a\tb", "organization")).toBe("Only printable characters.");
  });

  it("counts characters, not UTF-16 units", () => {
    expect(nameProblem("é".repeat(200), "organization")).toBeNull();
    expect(nameProblem("😀".repeat(200), "organization")).toBeNull();
  });
});

describe("setupCommand", () => {
  const facts = {
    organizationName: "Acme Engineering",
    organizationId: null,
    connectionName: "github",
    projectName: "checkout",
    projectId: null,
    agentName: "claude-runner-1",
    ttl: "8h",
  };

  it("quotes names and shows placeholders for what does not exist", () => {
    expect(setupCommand(0, facts)).toBe("magentos organizations create --name 'Acme Engineering'");
    expect(setupCommand(1, facts)).toBe(
      "magentos connections oauth --provider github --owner-type organization --owner-id <organization-id> --name github",
    );
    expect(setupCommand(2, { ...facts, organizationId: "o1" })).toBe(
      "magentos projects create --owner-type organization --owner-id o1 --name checkout",
    );
    expect(setupCommand(3, { ...facts, projectId: "p1" })).toBe(
      "magentos agents enroll claude-runner-1 --project-id p1 --ttl 8h",
    );
  });

  it("has nothing once done", () => {
    expect(setupCommand(SETUP_DONE, facts)).toBeNull();
  });
});

describe("setupTree", () => {
  it("nests what it creates and marks what exists", () => {
    const tree = setupTree({
      organization: { name: "Acme", created: true },
      connection: { name: "", created: false },
      project: { name: "checkout", created: false },
      repositories: [{ name: "acme/app", created: false }],
      agent: { name: "", created: false },
    });
    expect(tree.map(({ name, depth, created }) => [name, depth, created])).toEqual([
      ["Acme", 0, true],
      ["github", 1, false],
      ["checkout", 1, false],
      ["acme/app", 2, false],
      ["Your agent", 2, false],
    ]);
  });

  it("leaves out a skipped connection", () => {
    const tree = setupTree({
      organization: { name: "", created: false },
      connection: null,
      project: { name: "", created: false },
      repositories: [],
      agent: { name: "a", created: false },
    });
    expect(tree.map((node) => node.kind)).toEqual(["organization", "project", "agent"]);
  });
});

describe("approvalHint", () => {
  it("warns when nothing a person read stands before a merge", () => {
    expect(approvalHint(0)).toMatch(/no person reads them/);
    expect(approvalHint(1)).toBe("1 approval before the worker merges.");
    expect(approvalHint(2)).toBe("2 approvals before the worker merges.");
  });
});

describe("oauthReturn", () => {
  const waiting = JSON.stringify({ step: 1, organizationId: "o1", awaitingGithub: true });
  it("returns to the wizard while it waits, whoever else started", () => {
    expect(oauthReturn(waiting, "/organization")).toBe("/setup");
  });

  it("returns to the screen that started, and only to a known one", () => {
    expect(oauthReturn(null, "/organization")).toBe("/organization");
    expect(oauthReturn(null, "/project")).toBe("/project");
    expect(oauthReturn(null, "https://evil.example")).toBe("/connections");
    expect(oauthReturn(null, null)).toBe("/connections");
  });
});
