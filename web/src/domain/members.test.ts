import { describe, expect, it } from "vitest";
import type { AccountResponse } from "@/gen/AccountResponse";
import type { GroupResponse } from "@/gen/GroupResponse";
import type { UserResponse } from "@/gen/UserResponse";
import { groupTree, memberRows, moveTargets, parseInvites, personStatus, subtree } from "./members";

const group = (id: string, parent: string | null, name = id): GroupResponse => ({
  id,
  mrn: `mrn:io.magentos:group:${id}`,
  organization_id: "acme",
  parent_group_id: parent,
  name,
  created_at: "2026-11-25T10:00:00Z",
});

const user = (id: string, name: string, disabled = false): UserResponse => ({
  id,
  mrn: `mrn:io.magentos:user:${id}`,
  name,
  email: `${id}@example.com`,
  created_at: "2026-11-25T10:00:00Z",
  disabled_at: disabled ? "2026-11-25T11:00:00Z" : null,
});

const account = (id: string, status: AccountResponse["status"]): AccountResponse => ({
  id,
  mrn: `mrn:io.magentos:user:${id}`,
  email: `${id}@example.com`,
  display_name: id,
  status,
  instance_role: "member",
  created_at: "2026-11-25T09:00:00Z",
  activated_at: status === "invited" ? null : "2026-11-25T10:00:00Z",
  disabled_at: status === "disabled" ? "2026-11-25T11:00:00Z" : null,
});

// engineering > { platform > on-call, payments }, design
const GROUPS = [
  group("platform", "engineering"),
  group("design", null),
  group("engineering", null),
  group("on-call", "platform"),
  group("payments", "engineering"),
];

describe("groupTree", () => {
  it("lists groups depth first with siblings by name", () => {
    expect(groupTree(GROUPS).map((node) => [node.group.id, node.depth])).toEqual([
      ["design", 0],
      ["engineering", 0],
      ["payments", 1],
      ["platform", 1],
      ["on-call", 2],
    ]);
  });

  it("names the ancestors of each group", () => {
    const onCall = groupTree(GROUPS).find((node) => node.group.id === "on-call");
    expect(onCall?.ancestors).toEqual(["engineering", "platform"]);
  });

  it("puts a group whose parent is not listed at the top", () => {
    expect(groupTree([group("orphan", "gone")]).map((node) => node.depth)).toEqual([0]);
  });
});

describe("subtree and moveTargets", () => {
  it("collects a group and everything nested under it", () => {
    expect([...subtree(GROUPS, "engineering")].sort()).toEqual([
      "engineering",
      "on-call",
      "payments",
      "platform",
    ]);
  });

  it("never offers a group's own subtree as its new parent", () => {
    expect(moveTargets(GROUPS, "platform").map((node) => node.group.id)).toEqual([
      "design",
      "engineering",
      "payments",
    ]);
  });
});

describe("personStatus", () => {
  it("reads the account when there is one", () => {
    expect(personStatus(user("bob", "Bob"), account("bob", "invited"))).toEqual({
      status: "invited",
      since: "2026-11-25T09:00:00Z",
    });
  });

  it("falls back on the control plane's copy", () => {
    expect(personStatus(user("eva", "Eva", true), undefined).status).toBe("disabled");
    expect(personStatus(user("ana", "Ana"), undefined)).toEqual({ status: "active", since: null });
  });
});

describe("memberRows", () => {
  const users = [user("dan", "Dan"), user("alice", "Alice"), user("zoe", "Zoe")];
  const members = new Map([
    ["payments", ["alice"]],
    ["on-call", ["dan"]],
    ["design", ["alice"]],
  ]);
  const rows = (selected: string | null, nested: boolean) =>
    memberRows({ users, groups: GROUPS, members, accounts: undefined, selected, nested }).map(
      (row) => [row.user.id, row.groups.map((g) => g.id)],
    );

  it("shows a group's direct members only", () => {
    expect(rows("engineering", false)).toEqual([]);
    expect(rows("payments", false)).toEqual([["alice", ["payments"]]]);
  });

  it("adds the members of nested groups, saying which group holds each", () => {
    expect(rows("engineering", true)).toEqual([
      ["alice", ["payments"]],
      ["dan", ["on-call"]],
    ]);
  });

  it("shows everyone, in a group or not, with every group they are in", () => {
    expect(rows(null, false)).toEqual([
      ["alice", ["design", "payments"]],
      ["dan", ["on-call"]],
      ["zoe", []],
    ]);
  });
});

describe("parseInvites", () => {
  it("splits on lines, commas, and semicolons and names people after their address", () => {
    expect(parseInvites("bob@example.com\nChloe@Example.com, dan@example.com;").invites).toEqual([
      { email: "bob@example.com", displayName: "bob" },
      { email: "chloe@example.com", displayName: "chloe" },
      { email: "dan@example.com", displayName: "dan" },
    ]);
  });

  it("keeps the name of `Name <address>`", () => {
    expect(parseInvites('"Chloé Diallo" <chloe@example.com>').invites).toEqual([
      { email: "chloe@example.com", displayName: "Chloé Diallo" },
    ]);
  });

  it("counts a repeat once and returns what is not an address", () => {
    const { invites, problems } = parseInvites("bob@example.com\nBOB@example.com\nbob\na@b");
    expect(invites).toHaveLength(1);
    expect(problems).toEqual(["bob", "a@b"]);
  });
});
