import { describe, expect, it } from "vitest";
import type { GroupResponse } from "@/gen/GroupResponse";
import type { RoleBindingResponse } from "@/gen/RoleBindingResponse";
import type { RoleResponse } from "@/gen/RoleResponse";
import {
  accessSearch,
  type Directory,
  heldBy,
  permissionLabel,
  permissionRows,
  roleNameProblem,
} from "./access";

const role = (name: string, permissions: string[], predefined = true): RoleResponse => ({
  role: name as RoleResponse["role"],
  name,
  description: "",
  permissions,
  predefined,
  created_at: null,
});
const VIEW = "io.magentos.task.read";
const CREATE = "io.magentos.task.create";
const WATCH = "io.magentos.attempt.watch";
const REVIEW = "io.magentos.change.review";
const roles = [
  role("viewer", [VIEW]),
  role("member", [VIEW, CREATE, WATCH]),
  role("owner", [VIEW, CREATE, WATCH, "io.magentos.role.manage"]),
  role("reviewer", [REVIEW], false),
];
const group = (id: string, parent: string | null): GroupResponse => ({
  id,
  mrn: `mrn:io.magentos:group:${id}`,
  organization_id: "org",
  parent_group_id: parent,
  name: id,
  created_at: "2026-01-01T00:00:00Z",
});
const binding = (over: Partial<RoleBindingResponse>): RoleBindingResponse => ({
  id: "b",
  role: "member",
  role_name: "member",
  user_id: null,
  group_id: null,
  organization_id: null,
  project_id: null,
  agent_id: null,
  created_by: null,
  created_at: "2026-01-01T00:00:00Z",
  ...over,
});
const directory = (over: Partial<Directory> = {}): Directory => ({
  roles,
  bindings: [],
  groups: [],
  members: new Map(),
  projects: [],
  ...over,
});

describe("heldBy", () => {
  it("gives everyone viewer on the deployment", () => {
    const held = heldBy("ada", directory());
    expect(held.map((grant) => [grant.role.name, grant.scope.kind, grant.why.kind])).toEqual([
      ["viewer", "deployment", "everyone"],
    ]);
  });

  it("adds their own bindings, but not other people's", () => {
    const held = heldBy(
      "ada",
      directory({
        bindings: [
          binding({ user_id: "ada", project_id: "p1" }),
          binding({ user_id: "bob", project_id: "p2" }),
        ],
      }),
    );
    expect(held.filter((grant) => grant.why.kind === "binding").map((g) => g.scope)).toEqual([
      { kind: "project", id: "p1" },
    ]);
  });

  it("reaches members of a subgroup through the group's binding, and says which group", () => {
    const groups = [group("eng", null), group("platform", "eng")];
    const held = heldBy(
      "ada",
      directory({
        groups,
        members: new Map([["platform", ["ada"]]]),
        bindings: [binding({ group_id: "eng", organization_id: "org" })],
      }),
    );
    const through = held.find((grant) => grant.why.kind === "group");
    expect(through?.why.kind === "group" && through.why.member.id).toBe("platform");
    expect(
      heldBy(
        "bob",
        directory({ groups, bindings: [binding({ group_id: "eng", organization_id: "org" })] }),
      ).length,
    ).toBe(1);
  });

  it("makes a project's user the owner there, and an administrator's account the owner everywhere", () => {
    const held = heldBy(
      "ada",
      directory({
        projects: [
          {
            id: "p1",
            mrn: "mrn:io.magentos:project:p1",
            name: "shop",
            owner: { owner_type: "user", owner_id: "ada" },
            max_lease_seconds: 900,
            created_at: "2026-01-01T00:00:00Z",
          },
        ],
        accounts: [{ id: "ada", instance_role: "admin" } as never],
      }),
    );
    expect(held.map((grant) => grant.why.kind)).toEqual([
      "everyone",
      "instance_admin",
      "project_owner",
    ]);
  });
});

describe("permissionRows", () => {
  it("names the grants that allow a permission, and none when none does", () => {
    const held = heldBy(
      "ada",
      directory({ bindings: [binding({ user_id: "ada", project_id: "p1" })] }),
    );
    const rows = new Map(permissionRows(held).map((row) => [row.permission, row.grants]));
    expect(rows.get(VIEW)?.length).toBe(2);
    expect(rows.get(CREATE)?.map((grant) => grant.scope.kind)).toEqual(["project"]);
    expect(rows.get(REVIEW)).toEqual([]);
  });

  it("lets a role on an agent allow only what concerns the agent", () => {
    const held = heldBy(
      "ada",
      directory({ bindings: [binding({ user_id: "ada", agent_id: "a1" })] }),
    );
    const rows = new Map(permissionRows(held).map((row) => [row.permission, row.grants]));
    expect(rows.get(WATCH)?.map((grant) => grant.scope.kind)).toEqual(["agent"]);
    expect(rows.get(CREATE)).toEqual([]);
  });
});

describe("roleNameProblem", () => {
  it("accepts a free name, and refuses a taken or malformed one", () => {
    expect(roleNameProblem("triager", roles)).toBeNull();
    expect(roleNameProblem("Triager", roles)).not.toBeNull();
    expect(roleNameProblem("member", roles)).not.toBeNull();
    expect(roleNameProblem("reviewer", roles, "reviewer")).toBeNull();
  });
});

describe("labels and search", () => {
  it("prints a permission as area and action", () => {
    expect(permissionLabel("io.magentos.task.release_any")).toBe("task · release any");
  });

  it("falls back to the first tab", () => {
    expect(accessSearch({ tab: "nope" })).toEqual({ tab: "people" });
    expect(accessSearch({ tab: "roles", who: "u1" })).toEqual({ tab: "roles", who: "u1" });
  });
});
