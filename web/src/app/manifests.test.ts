import { describe, expect, it } from "vitest";
import {
  buildMap,
  externalOf,
  internalOf,
  legacyTarget,
  locateRoute,
} from "@/domain/workspace-map";
import { DELIVERY_RETRY, SECRET_SET } from "@/gen/ops";
import {
  AGENT_MANAGE,
  ATTEMPT_WATCH,
  CATALOG_MANAGE,
  CODE_READ,
  LOG_READ,
  SHELL_USE,
} from "@/workspace/capabilities";
import { MANIFESTS } from "./manifests";

const every = [
  AGENT_MANAGE,
  ATTEMPT_WATCH,
  CATALOG_MANAGE,
  CODE_READ,
  LOG_READ,
  SHELL_USE,
  SECRET_SET.capability,
  DELIVERY_RETRY.capability,
];
const access = (granted: string[], readsCatalog: boolean) => ({
  can: (capability: string) => granted.includes(capability),
  readsCatalog,
});
const operator = buildMap(MANIFESTS, access(every, true));
const agent = buildMap(MANIFESTS, access([], false));

const ids = (entries: { id: string }[]) => entries.map((entry) => entry.id);
const inSection = (map: typeof operator, id: string) =>
  ids(map.sections.find((section) => section.id === id)?.entries ?? []);

describe("the console's manifests", () => {
  it("give an operator the screens of the sidebar", () => {
    expect(inSection(operator, "screens")).toEqual([
      "atelier",
      "chat",
      "tasks",
      "reviews",
      "agents",
      "insights",
    ]);
  });

  it("leave an agent the screens it may read", () => {
    expect(inSection(agent, "screens")).toEqual(["atelier", "tasks", "reviews", "insights"]);
  });

  it("keep capacity and the enrolled agents under one entry", () => {
    const agents = operator.entries.find((entry) => entry.id === "agents");
    expect(agents?.tabs.map((tab) => tab.to)).toEqual(["/capacity", "/agents"]);
  });

  it("list every other page once, by what it is about", () => {
    expect(
      operator.sections
        .filter((section) => !["screens", "account"].includes(section.id))
        .map((section) => [section.id, ids(section.entries)]),
    ).toEqual([
      ["project", ["code", "inventory", "project-settings"]],
      ["organization", ["members", "connections", "secrets", "organization"]],
      ["activity", ["history", "graph", "dead-letters", "shell"]],
    ]);
  });

  it("drop a section with nothing to open, and a tab row of one", () => {
    expect(agent.sections.map((section) => section.id)).toEqual(["screens", "activity", "account"]);
    const history = agent.entries.find((entry) => entry.id === "history");
    expect(history?.tabs).toEqual([]);
  });

  it("keep a task's page on the board, and a tab on its entry", () => {
    expect(locateRoute("/tasks/0198", operator)?.entry.id).toBe("tasks");
    expect(locateRoute("/agents", operator)?.entry.id).toBe("agents");
    expect(locateRoute("/log", operator)?.entry.id).toBe("history");
    expect(locateRoute("/access", operator)?.entry.id).toBe("members");
    expect(locateRoute("/verification", operator)?.entry.id).toBe("project-settings");
    expect(locateRoute("/account", operator)?.entry.id).toBe("account");
  });

  it("claim no two pages at one address", () => {
    expect(() => buildMap(MANIFESTS, access(every, true))).not.toThrow();
  });
});

describe("the addresses before the map", () => {
  const OLD_PAGES = [
    "/",
    "/chat",
    "/tasks",
    "/tasks/0198",
    "/reviews",
    "/capacity",
    "/insights",
    "/changes",
    "/graph",
    "/agents",
    "/code",
    "/connections",
    "/organization",
    "/members",
    "/access",
    "/project",
    "/secrets",
    "/inventory",
    "/verification",
    "/kits",
    "/governance",
    "/log",
    "/dead-letters",
    "/shell",
    "/account",
  ];
  const scope = { org: "acme", project: "web" };

  it("each have a scoped address, which leads back to the same page", () => {
    for (const old of OLD_PAGES) {
      expect(legacyTarget(old, MANIFESTS), old).not.toBeNull();
      const address = externalOf(old, scope, MANIFESTS);
      expect(address, old).not.toBeNull();
      expect(internalOf(address as string, MANIFESTS), old).toEqual({
        to: old,
        scope: old === "/account" ? {} : expect.objectContaining({ org: "acme" }),
      });
    }
  });

  it("nest the tabs under their entry", () => {
    expect(externalOf("/capacity", scope, MANIFESTS)).toBe("/o/acme/p/web/agents/capacity");
    expect(externalOf("/access", scope, MANIFESTS)).toBe("/o/acme/members/roles");
    expect(externalOf("/kits", scope, MANIFESTS)).toBe("/o/acme/p/web/project/kits");
    expect(externalOf("/log", scope, MANIFESTS)).toBe("/o/acme/p/web/history/log");
  });
});
