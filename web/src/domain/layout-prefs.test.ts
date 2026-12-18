import { describe, expect, it } from "vitest";
import {
  arrange,
  BAR_SIZE,
  EMPTY_PREFS,
  isFolded,
  move,
  parsePrefs,
  toggleFolded,
  toggleHidden,
  togglePin,
} from "./layout-prefs";
import { buildMap, type Manifest } from "./workspace-map";

const entry = (id: string, section: Manifest["section"], extra: Partial<Manifest> = {}) =>
  ({ id, segment: id, label: id, section, scope: "project", ...extra }) satisfies Manifest;

const MANIFESTS: Manifest[] = [
  entry("atelier", "screens"),
  entry("tasks", "screens"),
  entry("reviews", "screens"),
  entry("insights", "screens"),
  entry("agents", "screens"),
  entry("chat", "screens", { needs: () => false }),
  entry("code", "project"),
  entry("graph", "activity"),
  entry("log", "activity"),
  entry("account", "account", { scope: "none" }),
];
const map = buildMap(MANIFESTS, { can: () => true, readsCatalog: true });
const ids = (entries: { id: string }[]) => entries.map((one) => one.id);

describe("the bottom bar", () => {
  it("holds the first screens until the person chooses", () => {
    expect(ids(arrange(map, EMPTY_PREFS).bar)).toEqual(["atelier", "tasks", "reviews", "insights"]);
  });

  it("holds what the person pinned, and no more than it has room for", () => {
    let prefs = togglePin(EMPTY_PREFS, map, "tasks"); // unpins a default one
    expect(ids(arrange(map, prefs).bar)).toEqual(["atelier", "reviews", "insights"]);
    prefs = togglePin(prefs, map, "code");
    expect(ids(arrange(map, prefs).bar)).toEqual(["atelier", "reviews", "insights", "code"]);
    expect(togglePin(prefs, map, "graph")).toBe(prefs);
    expect(arrange(map, prefs).bar).toHaveLength(BAR_SIZE);
  });

  it("drops a pin to a page the person can no longer open", () => {
    const stale = { ...EMPTY_PREFS, pinned: ["chat", "nowhere", "tasks"] };
    expect(ids(arrange(map, stale).bar)).toEqual(["tasks"]);
  });
});

describe("the sidebar", () => {
  it("leaves out what is hidden, and keeps it for the editor", () => {
    let prefs = toggleHidden(EMPTY_PREFS, "graph");
    expect(
      ids(arrange(map, prefs).sections.find((s) => s.id === "activity")?.entries ?? []),
    ).toEqual(["log"]);
    prefs = toggleHidden(prefs, "log");
    const activity = arrange(map, prefs).sections.find((s) => s.id === "activity");
    expect(activity?.entries).toEqual([]);
    // The editor still lists them, to show them again.
    expect(ids(activity?.all ?? [])).toEqual(["graph", "log"]);
  });

  it("keeps the atelier and the account in view", () => {
    expect(toggleHidden(EMPTY_PREFS, "account")).toBe(EMPTY_PREFS);
    expect(toggleHidden(EMPTY_PREFS, "atelier")).toBe(EMPTY_PREFS);
  });

  it("orders a section as the person moved it, and others as they were", () => {
    const prefs = move(EMPTY_PREFS, map, "log", -1);
    const activity = arrange(map, prefs).sections.find((s) => s.id === "activity");
    expect(ids(activity?.entries ?? [])).toEqual(["log", "graph"]);
    expect(
      ids(arrange(map, prefs).sections.find((s) => s.id === "screens")?.entries ?? []),
    ).toEqual(["atelier", "tasks", "reviews", "insights", "agents"]);
  });

  it("stops at the ends of a section", () => {
    expect(move(EMPTY_PREFS, map, "atelier", -1)).toBe(EMPTY_PREFS);
    expect(move(EMPTY_PREFS, map, "log", 1)).toBe(EMPTY_PREFS);
  });

  it("folds the activity by default, until the person decides", () => {
    expect(isFolded(EMPTY_PREFS, "activity")).toBe(true);
    expect(isFolded(EMPTY_PREFS, "project")).toBe(false);
    const opened = toggleFolded(EMPTY_PREFS, "activity");
    expect(isFolded(opened, "activity")).toBe(false);
    expect(isFolded(toggleFolded(opened, "project"), "project")).toBe(true);
  });
});

describe("stored preferences", () => {
  it("read whatever storage held", () => {
    expect(parsePrefs(null)).toEqual(EMPTY_PREFS);
    expect(parsePrefs("junk")).toEqual(EMPTY_PREFS);
    expect(parsePrefs({ pinned: ["tasks", 3], hidden: "x", folded: [] })).toEqual({
      pinned: ["tasks"],
      hidden: [],
      order: [],
      folded: [],
    });
  });
});
