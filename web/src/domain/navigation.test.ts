import { describe, expect, it } from "vitest";
import { currentScreen, type NavAccess, pages, screens, settingsGroups } from "./navigation";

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
      "capacity",
      "insights",
      "inventory",
    ]);
  });

  it("leaves an agent the screens it may read", () => {
    expect(ids(screens(agent))).toEqual(["atelier", "tasks", "reviews", "insights"]);
  });

  it("offers the inventory to whoever manages skills or guardrails", () => {
    expect(ids(screens({ ...agent, managesSkills: true }))).toContain("inventory");
    expect(ids(screens({ ...agent, managesGuardrails: true }))).toContain("inventory");
    expect(ids(screens(agent))).not.toContain("inventory");
  });
});

describe("settingsGroups", () => {
  it("keeps every page set once in the hub, by theme", () => {
    expect(settingsGroups(operator).map((group) => [group.id, ids(group.items)])).toEqual([
      [
        "project",
        ["project-settings", "project-repositories", "placement", "verification", "code"],
      ],
      ["access", ["members", "access", "agents", "account"]],
      ["integrations", ["organization", "connections", "secrets"]],
      ["advanced", ["changes", "graph", "log", "dead-letters", "shell"]],
    ]);
  });

  it("drops a group with nothing to open", () => {
    expect(settingsGroups(agent).map((group) => group.id)).toEqual(["access", "advanced"]);
  });
});

describe("currentScreen", () => {
  it("matches the Atelier on the root only", () => {
    expect(currentScreen("/", operator)).toBe("atelier");
    expect(currentScreen("/tasks", operator)).toBe("tasks");
  });

  it("keeps a task's page on the board, and hub pages on Settings", () => {
    expect(currentScreen("/tasks/0198", operator)).toBe("tasks");
    expect(currentScreen("/tasksx", operator)).toBe("settings");
    expect(currentScreen("/members", operator)).toBe("settings");
  });
});

describe("pages", () => {
  it("names hub pages after Settings", () => {
    const labels = pages(operator).map((page) => page.label);
    expect(labels).toContain("Atelier");
    expect(labels).toContain("Settings · Members and groups");
    expect(labels).toContain("Settings · Task graph");
    expect(labels).toContain("Settings · Roles and access");
  });
});
