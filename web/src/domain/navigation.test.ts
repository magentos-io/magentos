import { describe, expect, it } from "vitest";
import { currentEntry, type NavAccess, pages, placeOf, screens, sections } from "./navigation";

const operator: NavAccess = {
  readsCatalog: true,
  readsCode: true,
  managesCatalog: true,
  managesAgents: true,
  setsSecrets: true,
  watchesAttempts: true,
  readsLog: true,
  retriesDeliveries: true,
  managesGuardrails: true,
  managesSkills: true,
  usesShell: true,
};

const agent: NavAccess = {
  readsCatalog: false,
  readsCode: false,
  managesCatalog: false,
  managesAgents: false,
  setsSecrets: false,
  watchesAttempts: false,
  readsLog: false,
  retriesDeliveries: false,
  managesGuardrails: false,
  managesSkills: false,
  usesShell: false,
};

const ids = (leaves: { id: string }[]) => leaves.map((leaf) => leaf.id);

describe("screens", () => {
  it("gives an operator the screens of the sidebar", () => {
    expect(ids(screens(operator))).toEqual([
      "atelier",
      "chat",
      "tasks",
      "reviews",
      "agents",
      "insights",
    ]);
  });

  it("leaves an agent the screens it may read", () => {
    expect(ids(screens(agent))).toEqual(["atelier", "tasks", "reviews", "insights"]);
  });

  it("keeps capacity and the enrolled agents under one entry", () => {
    const agents = screens(operator).find((entry) => entry.id === "agents");
    expect(agents?.tabs?.map((tab) => tab.to)).toEqual(["/capacity", "/agents"]);
  });
});

describe("sections", () => {
  it("lists every other page once, by what it is about", () => {
    expect(sections(operator).map((section) => [section.id, ids(section.items)])).toEqual([
      ["project", ["code", "inventory", "project-settings"]],
      ["organization", ["members", "connections", "secrets", "organization"]],
      ["activity", ["history", "graph", "dead-letters", "shell"]],
    ]);
  });

  it("offers skills and guardrails to whoever manages either", () => {
    const project = (access: NavAccess) =>
      ids(sections(access).find((section) => section.id === "project")?.items ?? []);
    expect(project({ ...agent, managesSkills: true })).toContain("inventory");
    expect(project({ ...agent, managesGuardrails: true })).toContain("inventory");
  });

  it("drops a section with nothing to open, and a tab row of one", () => {
    expect(sections(agent).map((section) => section.id)).toEqual(["activity"]);
    const history = sections(agent)[0]?.items[0];
    expect(history?.id).toBe("history");
    // Without the change log, History is one page: no tabs.
    expect(history?.tabs).toBeUndefined();
  });
});

describe("placeOf", () => {
  it("matches the Atelier on the root only", () => {
    expect(currentEntry("/", operator)).toBe("atelier");
    expect(currentEntry("/tasks", operator)).toBe("tasks");
  });

  it("keeps a task's page on the board, and a tab on its entry", () => {
    expect(currentEntry("/tasks/0198", operator)).toBe("tasks");
    expect(currentEntry("/tasksx", operator)).toBeNull();
    expect(currentEntry("/agents", operator)).toBe("agents");
    expect(currentEntry("/log", operator)).toBe("history");
    expect(currentEntry("/access", operator)).toBe("members");
    expect(currentEntry("/verification", operator)).toBe("project-settings");
  });

  it("names the section and the tab of the page", () => {
    const place = placeOf("/access", operator);
    expect(place?.section?.title).toBe("Organization");
    expect(place?.tab?.label).toBe("Roles and access");
    expect(placeOf("/account", operator)?.entry.id).toBe("account");
  });
});

describe("pages", () => {
  it("lists each tab as a page, under its entry's name", () => {
    const labels = pages(operator).map((page) => page.label);
    expect(labels).toContain("Atelier");
    expect(labels).toContain("Members and roles · Members and groups");
    expect(labels).toContain("Members and roles · Roles and access");
    expect(labels).toContain("History · Change log");
    expect(labels).toContain("Task graph");
    expect(labels).toContain("Your account");
  });
});
