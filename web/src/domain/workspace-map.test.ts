import { describe, expect, it } from "vitest";
import {
  buildMap,
  externalOf,
  hrefOf,
  internalOf,
  legacyTarget,
  locate,
  locateRoute,
  type Manifest,
  type MapPage,
  type WorkspaceAccess,
  widgetsIn,
} from "./workspace-map";

const access = (granted: string[]): WorkspaceAccess => ({
  can: (capability) => granted.includes(capability),
  readsCatalog: granted.includes("catalog.read"),
});

const MANIFESTS: Manifest[] = [
  {
    id: "atelier",
    segment: "",
    label: "Atelier",
    section: "screens",
    scope: "project",
    keys: "G O",
    legacy: "/",
  },
  {
    id: "tasks",
    segment: "tasks",
    label: "Tasks",
    section: "screens",
    scope: "project",
    keys: "G T",
    legacy: "/tasks",
  },
  {
    id: "agents",
    segment: "agents",
    label: "Agents",
    section: "screens",
    scope: "project",
    needs: (a) => a.can("agent.manage"),
    tabs: [
      { segment: "capacity", label: "Capacity and placement", keys: "G Y", legacy: "/capacity" },
      { segment: "enrolled", label: "Enrolled agents and tokens", keys: "G A", legacy: "/agents" },
    ],
  },
  {
    id: "members",
    segment: "members",
    label: "Members and roles",
    section: "organization",
    scope: "organization",
    needs: (a) => a.can("catalog.read"),
    tabs: [
      { segment: "people", label: "Members and groups", legacy: "/members" },
      { segment: "roles", label: "Roles and access", legacy: "/access" },
    ],
  },
  {
    id: "history",
    segment: "history",
    label: "History",
    section: "activity",
    scope: "project",
    tabs: [
      { segment: "changes", label: "Every change", legacy: "/changes" },
      { segment: "log", label: "Change log", needs: (a) => a.can("log.read"), legacy: "/log" },
    ],
  },
  {
    id: "account",
    segment: "account",
    label: "Your account",
    section: "account",
    scope: "none",
    legacy: "/account",
  },
];

const ids = (entries: { id: string }[]) => entries.map((entry) => entry.id);
const operator = access(["agent.manage", "catalog.read", "log.read"]);
const agent = access([]);

describe("buildMap", () => {
  it("keeps the entries the caller may open, in manifest order", () => {
    expect(ids(buildMap(MANIFESTS, operator).entries)).toEqual([
      "atelier",
      "tasks",
      "agents",
      "members",
      "history",
      "account",
    ]);
    expect(ids(buildMap(MANIFESTS, agent).entries)).toEqual([
      "atelier",
      "tasks",
      "history",
      "account",
    ]);
  });

  it("groups entries into sections and leaves out an empty one", () => {
    expect(buildMap(MANIFESTS, operator).sections.map((s) => s.id)).toEqual([
      "screens",
      "organization",
      "activity",
      "account",
    ]);
    expect(buildMap(MANIFESTS, agent).sections.map((s) => s.id)).toEqual([
      "screens",
      "activity",
      "account",
    ]);
  });

  it("shows tabs only when two pages are left, without changing the URL", () => {
    const history = (a: WorkspaceAccess) =>
      buildMap(MANIFESTS, a).entries.find((entry) => entry.id === "history");
    expect(history(operator)?.tabs.map((tab) => tab.path)).toEqual([
      "history/changes",
      "history/log",
    ]);
    expect(history(agent)?.tabs).toEqual([]);
    expect(history(agent)?.pages.map((page) => page.path)).toEqual(["history/changes"]);
  });

  it("lists every page flat for the palette, under the entry's name", () => {
    const labels = buildMap(MANIFESTS, operator).pages.map((page) => page.label);
    expect(labels).toContain("Atelier");
    expect(labels).toContain("Members and roles · Roles and access");
    expect(labels).toContain("History · Change log");
    expect(labels).not.toContain("Members and roles");
  });

  it("refuses two pages at one path", () => {
    const twice: Manifest[] = [
      MANIFESTS[1] as Manifest,
      { ...(MANIFESTS[1] as Manifest), id: "again" },
    ];
    expect(() => buildMap(twice, operator)).toThrow(/tasks/);
  });
});

describe("hrefOf", () => {
  const map = buildMap(MANIFESTS, operator);
  const page = (path: string): MapPage => {
    const found = map.pages.find((candidate) => candidate.path === path);
    if (found === undefined) throw new Error(`no page at "${path}"`);
    return found;
  };

  it("puts the scope an entry lives in before its path", () => {
    const scope = { org: "acme", project: "web" };
    expect(hrefOf(page(""), scope)).toBe("/o/acme/p/web");
    expect(hrefOf(page("agents/capacity"), scope)).toBe("/o/acme/p/web/agents/capacity");
    expect(hrefOf(page("members/roles"), scope)).toBe("/o/acme/members/roles");
    expect(hrefOf(page("account"), scope)).toBe("/account");
  });

  it("escapes what a name may hold", () => {
    expect(hrefOf(page("tasks"), { org: "a b", project: "c/d" })).toBe("/o/a%20b/p/c%2Fd/tasks");
  });

  it("has no href for a project page without a project", () => {
    expect(hrefOf(page("tasks"), { org: "acme" })).toBeNull();
    expect(hrefOf(page("members/people"), { org: "acme" })).toBe("/o/acme/members/people");
    expect(hrefOf(page("members/people"), {})).toBeNull();
  });
});

describe("locate", () => {
  const map = buildMap(MANIFESTS, operator);

  it("reads the scope, the entry and the tab from a path", () => {
    const place = locate("/o/acme/p/web/agents/enrolled", map);
    expect(place?.scope).toEqual({ org: "acme", project: "web" });
    expect(place?.entry.id).toBe("agents");
    expect(place?.page.tabLabel).toBe("Enrolled agents and tokens");
    expect(place?.section.id).toBe("screens");
  });

  it("matches the Atelier on the project root only", () => {
    expect(locate("/o/acme/p/web", map)?.entry.id).toBe("atelier");
    expect(locate("/o/acme/p/web/", map)?.entry.id).toBe("atelier");
    expect(locate("/o/acme/p/web/tasksx", map)).toBeNull();
  });

  it("keeps what follows an entry's path on that entry", () => {
    const place = locate("/o/acme/p/web/tasks/0198", map);
    expect(place?.entry.id).toBe("tasks");
    expect(place?.rest).toBe("0198");
  });

  it("decodes names and finds organization pages without a project", () => {
    expect(locate("/o/a%20b/p/c%2Fd/tasks", map)?.scope).toEqual({ org: "a b", project: "c/d" });
    expect(locate("/o/acme/members/roles", map)?.entry.id).toBe("members");
    expect(locate("/o/acme/p/web/members/roles", map)).toBeNull();
    expect(locate("/account", map)?.entry.id).toBe("account");
  });

  it("does not find a page the caller may not open", () => {
    expect(locate("/o/acme/p/web/agents/capacity", buildMap(MANIFESTS, agent))).toBeNull();
  });

  it("round-trips every page through its href", () => {
    const scope = { org: "acme", project: "web" };
    for (const page of map.pages) {
      const href = hrefOf(page, scope);
      expect(href).not.toBeNull();
      expect(locate(href as string, map)?.page.path).toBe(page.path);
    }
  });
});

describe("legacyTarget", () => {
  it("sends each old flat path to its entry and tab", () => {
    expect(legacyTarget("/capacity", MANIFESTS)).toMatchObject({
      path: "agents/capacity",
      rest: "",
    });
    expect(legacyTarget("/agents", MANIFESTS)).toMatchObject({ path: "agents/enrolled", rest: "" });
    expect(legacyTarget("/access", MANIFESTS)).toMatchObject({ path: "members/roles", rest: "" });
    expect(legacyTarget("/tasks/0198", MANIFESTS)).toMatchObject({ path: "tasks", rest: "0198" });
  });

  it("knows nothing of a path that was never there, or of a prefix by accident", () => {
    expect(legacyTarget("/nowhere", MANIFESTS)).toBeNull();
    expect(legacyTarget("/tasksx", MANIFESTS)).toBeNull();
  });

  it("redirects whatever the caller may open: the target page decides", () => {
    expect(legacyTarget("/log", MANIFESTS)).toMatchObject({ path: "history/log", rest: "" });
  });
});

describe("externalOf and internalOf", () => {
  const scope = { org: "acme", project: "web" };

  it("shows an in-app route at its scoped, nested address", () => {
    expect(externalOf("/", scope, MANIFESTS)).toBe("/o/acme/p/web");
    expect(externalOf("/capacity", scope, MANIFESTS)).toBe("/o/acme/p/web/agents/capacity");
    expect(externalOf("/tasks/0198", scope, MANIFESTS)).toBe("/o/acme/p/web/tasks/0198");
    expect(externalOf("/access", scope, MANIFESTS)).toBe("/o/acme/members/roles");
    expect(externalOf("/account", scope, MANIFESTS)).toBe("/account");
  });

  it("leaves a route alone when it is no page, or the scope is short", () => {
    expect(externalOf("/setup", scope, MANIFESTS)).toBeNull();
    expect(externalOf("/tasks", { org: "acme" }, MANIFESTS)).toBeNull();
  });

  it("goes back from an address to the in-app route and its scope", () => {
    expect(internalOf("/o/acme/p/web", MANIFESTS)).toEqual({ to: "/", scope });
    expect(internalOf("/o/acme/p/web/agents/enrolled", MANIFESTS)).toEqual({
      to: "/agents",
      scope,
    });
    expect(internalOf("/o/acme/p/web/tasks/0198", MANIFESTS)).toEqual({
      to: "/tasks/0198",
      scope,
    });
    expect(internalOf("/o/acme/members/roles", MANIFESTS)).toEqual({
      to: "/access",
      scope: { org: "acme" },
    });
    expect(internalOf("/account", MANIFESTS)).toEqual({ to: "/account", scope: {} });
  });

  it("does not take an old flat path for a scoped one", () => {
    expect(internalOf("/tasks", MANIFESTS)).toBeNull();
    expect(internalOf("/o/acme/p/web/nowhere", MANIFESTS)).toBeNull();
  });
});

describe("locateRoute", () => {
  const map = buildMap(MANIFESTS, operator);

  it("finds the entry and tab of an in-app route", () => {
    expect(locateRoute("/", map)?.entry.id).toBe("atelier");
    expect(locateRoute("/agents", map)?.page.tabLabel).toBe("Enrolled agents and tokens");
    expect(locateRoute("/tasks/0198", map)?.entry.id).toBe("tasks");
    expect(locateRoute("/access", map)?.section.id).toBe("organization");
    expect(locateRoute("/tasksx", map)).toBeNull();
  });

  it("does not find a page the caller may not open", () => {
    expect(locateRoute("/capacity", buildMap(MANIFESTS, agent))).toBeNull();
  });
});

describe("widgetsIn", () => {
  const widgets = [
    { id: "alerts", slot: "atelier.aside" },
    { id: "secret", slot: "atelier.aside", needs: (a: WorkspaceAccess) => a.can("agent.manage") },
    { id: "other", slot: "tasks.aside" },
  ];

  it("lists the widgets of a slot the caller may see", () => {
    expect(widgetsIn("atelier.aside", widgets, operator).map((w) => w.id)).toEqual([
      "alerts",
      "secret",
    ]);
    expect(widgetsIn("atelier.aside", widgets, agent).map((w) => w.id)).toEqual(["alerts"]);
    expect(widgetsIn("nowhere", widgets, operator)).toEqual([]);
  });
});
