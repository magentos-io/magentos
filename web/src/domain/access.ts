/**
 * What the authorization center derives from the API's answers: who holds
 * which role where, and why. The API decides every request; this only
 * arranges what it lists, the way `docs/AUTHORIZATION.md` describes, so a
 * person can see which grant gave them a permission.
 */
import type { AccountResponse } from "@/gen/AccountResponse";
import type { GroupResponse } from "@/gen/GroupResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { USER_PERMISSIONS } from "@/gen/permissions";
import type { RoleBindingResponse } from "@/gen/RoleBindingResponse";
import type { RoleResponse } from "@/gen/RoleResponse";
import { subtree } from "./members";

/** Where a role applies. */
export type Scope =
  | { kind: "deployment" }
  | { kind: "organization"; id: string }
  | { kind: "project"; id: string }
  | { kind: "agent"; id: string };

/** Why someone holds a role. */
export type Why =
  | { kind: "everyone" }
  | { kind: "instance_admin" }
  | { kind: "project_owner" }
  | { kind: "binding"; binding: RoleBindingResponse }
  /** Through a group: `member` is the group the person belongs to, which is
   * the binding's group or one of its subgroups. */
  | { kind: "group"; binding: RoleBindingResponse; member: GroupResponse };

/** One role someone holds, where, and why. */
export type Held = { role: RoleResponse; scope: Scope; why: Why };

/** What the permissions of an agent's scope may be: what concerns an agent
 * and its work, as `concerns_agent` says. */
const AGENT_PERMISSIONS = new Set([
  "io.magentos.attempt.watch",
  "io.magentos.attempt.steer",
  "io.magentos.agent.stop",
  "io.magentos.role.manage",
]);

const scopeOf = (binding: RoleBindingResponse): Scope | null =>
  binding.organization_id
    ? { kind: "organization", id: binding.organization_id }
    : binding.project_id
      ? { kind: "project", id: binding.project_id }
      : binding.agent_id
        ? { kind: "agent", id: binding.agent_id }
        : null;

/** The key of the role a binding gives, as `GET /v1/roles` names it. */
const roleKey = (role: RoleResponse["role"]) => String(role);

export type Directory = {
  roles: readonly RoleResponse[];
  bindings: readonly RoleBindingResponse[];
  groups: readonly GroupResponse[];
  /** The people directly in each group. */
  members: ReadonlyMap<string, readonly string[]>;
  projects: readonly ProjectResponse[];
  /** The identity service's accounts, when the caller may read them. */
  accounts?: readonly AccountResponse[];
};

/** Every role `userId` holds, with where and why: what everyone holds, what
 * their account or their projects give, their bindings, and their groups'. */
export function heldBy(userId: string, directory: Directory): Held[] {
  const roles = new Map(directory.roles.map((role) => [roleKey(role.role), role]));
  const named = (name: string) => roles.get(name);
  const held: Held[] = [];
  const viewer = named("viewer");
  if (viewer) held.push({ role: viewer, scope: { kind: "deployment" }, why: { kind: "everyone" } });
  const owner = named("owner");
  const account = directory.accounts?.find((candidate) => candidate.id === userId);
  if (owner && account?.instance_role === "admin") {
    held.push({ role: owner, scope: { kind: "deployment" }, why: { kind: "instance_admin" } });
  }
  if (owner) {
    for (const project of directory.projects) {
      if (project.owner?.owner_type === "user" && project.owner.owner_id === userId) {
        held.push({
          role: owner,
          scope: { kind: "project", id: project.id },
          why: { kind: "project_owner" },
        });
      }
    }
  }
  const memberOf = directory.groups.filter((group) =>
    (directory.members.get(group.id) ?? []).includes(userId),
  );
  for (const binding of directory.bindings) {
    const role = roles.get(roleKey(binding.role));
    const scope = scopeOf(binding);
    if (!role || !scope) continue;
    if (binding.user_id === userId) {
      held.push({ role, scope, why: { kind: "binding", binding } });
    } else if (binding.group_id) {
      const reached = subtree(directory.groups, binding.group_id);
      const member = memberOf.find((group) => reached.has(group.id));
      if (member) held.push({ role, scope, why: { kind: "group", binding, member } });
    }
  }
  return held;
}

/** One permission and the grants that allow it. */
export type PermissionRow = { permission: string; grants: Held[] };

/** Every permission a person can be given, with the grants that allow it:
 * none means a request needing it is refused. A role on an agent allows
 * only what concerns the agent. */
export function permissionRows(held: readonly Held[]): PermissionRow[] {
  return USER_PERMISSIONS.map((permission) => ({
    permission,
    grants: held.filter(
      (grant) =>
        grant.role.permissions.includes(permission) &&
        (grant.scope.kind !== "agent" || AGENT_PERMISSIONS.has(permission)),
    ),
  }));
}

/** `io.magentos.task.release_any` as "task · release any". */
export function permissionLabel(permission: string): string {
  const [area, ...action] = permission.replace(/^io\.magentos\./, "").split(".");
  return `${area} · ${action.join(".").replaceAll("_", " ")}`;
}

/** Whether a role of this name can be defined: lower-case letters, digits,
 * `-` and `_`, as the API validates, and not a predefined role's name. */
export function roleNameProblem(name: string, roles: readonly RoleResponse[], own?: string) {
  if (!/^[a-z0-9_-]{1,64}$/.test(name)) {
    return "Use 1 to 64 lower-case letters, digits, - or _.";
  }
  if (roles.some((role) => role.name === name && roleKey(role.role) !== own)) {
    return "A role has this name already.";
  }
  return null;
}

/** The scope of a binding, for a table. */
export function bindingScope(binding: RoleBindingResponse): Scope | null {
  return scopeOf(binding);
}

export const ACCESS_TABS = [
  { value: "people", label: "People" },
  { value: "roles", label: "Roles" },
  { value: "bindings", label: "Who holds what" },
] as const;
export type AccessTab = (typeof ACCESS_TABS)[number]["value"];

export type AccessSearch = { tab: AccessTab; who?: string };

/** The search of the center's address, with a value for what is missing or unknown. */
export function accessSearch(search: Record<string, unknown>): AccessSearch {
  const tab = ACCESS_TABS.find((candidate) => candidate.value === search.tab)?.value;
  const who = typeof search.who === "string" && search.who !== "" ? search.who : undefined;
  return { tab: tab ?? "people", ...(who ? { who } : {}) };
}
