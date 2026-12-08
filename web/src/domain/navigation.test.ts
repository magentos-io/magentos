import { describe, expect, it } from "vitest";
import {
  currentEntry,
  holdsCurrent,
  isOpen,
  type NavAccess,
  navigation,
  pages,
  readFolding,
} from "./navigation";

const operator: NavAccess = {
  readsCatalog: true,
  readsCode: true,
  managesCatalog: true,
  managesAgents: true,
  setsSecrets: true,
  watchesAttempts: true,
  readsLog: true,
  retriesDeliveries: true,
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
  usesShell: false,
};

const ids = (access: NavAccess) =>
  navigation(access).map((section) => [section.id, section.items.map((item) => item.id)]);

describe("navigation", () => {
  it("groups an operator's pages by scope", () => {
    expect(ids(operator)).toEqual([
      ["project", ["overview", "tasks", "changes", "runners", "code", "project-settings"]],
      ["organization", ["organization-overview", "members", "agents", "connections", "secrets"]],
      ["operations", ["log", "dead-letters", "shell"]],
    ]);
  });

  it("leaves an agent its project's work and no empty section", () => {
    expect(ids(agent)).toEqual([["project", ["overview", "tasks", "changes"]]]);
  });

  it("lists the settings sections after General, which the item leads to", () => {
    const settings = navigation(operator)[0]?.items.find((item) => item.id === "project-settings");
    expect(settings?.children?.map((child) => child.hash)).toEqual([
      "repositories",
      "secrets",
      "tags",
      "danger",
    ]);
  });
});

describe("currentEntry", () => {
  const items = navigation(operator).flatMap((section) => section.items);
  const item = (id: string) => {
    const found = items.find((candidate) => candidate.id === id);
    if (!found) throw new Error(id);
    return found;
  };

  it("matches the overview on the root only", () => {
    expect(currentEntry(item("overview"), "/", "")).toBe("overview");
    expect(currentEntry(item("overview"), "/tasks", "")).toBeNull();
  });

  it("matches a task's page as the task list, and the graph as its view", () => {
    expect(currentEntry(item("tasks"), "/tasks/0198", "")).toBe("tasks");
    expect(currentEntry(item("tasks"), "/graph", "")).toBe("graph");
    expect(currentEntry(item("tasks"), "/tasksx", "")).toBeNull();
    expect(holdsCurrent(item("tasks"), "/changes", "")).toBe(false);
  });

  it("matches a settings section by hash, and the page without one", () => {
    const settings = item("project-settings");
    expect(currentEntry(settings, "/project", "")).toBe("project-settings");
    expect(currentEntry(settings, "/project", "general")).toBe("project-settings");
    expect(currentEntry(settings, "/project", "repositories")).toBe("project-repositories");
  });
});

describe("pages", () => {
  it("names each page by its section and its parent", () => {
    const labels = pages(navigation(operator)).map((page) => page.label);
    expect(labels).toContain("Project · Tasks");
    expect(labels).toContain("Project · Tasks · Graph");
    expect(labels).toContain("Project · Settings · Repositories");
    expect(labels).toContain("Organization · Overview");
  });
});

describe("folding", () => {
  it("reads what was stored, and nothing from garbage", () => {
    const storage = (value: string | null) => ({ getItem: () => value });
    expect(readFolding(storage('{"operations":false,"x":"no"}'))).toEqual({
      operations: false,
    });
    expect(readFolding(storage("not json"))).toEqual({});
    expect(readFolding(storage("[true]"))).toEqual({});
    expect(readFolding(undefined)).toEqual({});
  });

  it("follows the default until folded", () => {
    expect(isOpen({}, "operations", true)).toBe(true);
    expect(isOpen({ operations: false }, "operations", true)).toBe(false);
  });
});
