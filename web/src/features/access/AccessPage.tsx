/**
 * The authorization center: the roles the deployment has, who holds which
 * role where, and, for one person, what they may do and which grant says so.
 * Reading needs the catalog; giving and taking back roles, and defining
 * custom ones, are `role.manage`, which the API checks on every write.
 */
import { useNavigate, useSearch } from "@tanstack/react-router";
import { MoreHorizontal, Plus } from "lucide-react";
import { useState } from "react";
import {
  useAccounts,
  useGroupMembers,
  useOrganizationsGroups,
  useRoleBindings,
  useRoles,
  useUsers,
} from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty } from "@/components/ui/empty";
import { Select } from "@/components/ui/input";
import { PAGE } from "@/components/ui/layout";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  ACCESS_TABS,
  type AccessSearch,
  type AccessTab,
  bindingScope,
  type Directory,
  type Held,
  heldBy,
  permissionLabel,
  permissionRows,
  type Scope,
  type Why,
} from "@/domain/access";
import { age, day } from "@/domain/format";
import { ROLE_DEFINE, ROLE_DELETE, ROLE_EDIT, ROLE_GIVE, ROLE_TAKE_BACK } from "@/gen/ops";
import type { RoleBindingResponse } from "@/gen/RoleBindingResponse";
import type { RoleResponse } from "@/gen/RoleResponse";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { type Choices, GiveRoleDialog, TakeBackDialog } from "./BindingDialogs";
import { DeleteRoleDialog, RoleDialog } from "./RoleDialogs";

export function AccessPage() {
  const search: AccessSearch = useSearch({ from: "/access" });
  const navigate = useNavigate({ from: "/access" });
  const workspace = useWorkspace();
  const { readsCatalog, can, offers, organizations, allProjects, agents, agentName } = workspace;
  const roles = useRoles(readsCatalog);
  const bindings = useRoleBindings(readsCatalog);
  const users = useUsers(readsCatalog);
  const accounts = useAccounts(can(CATALOG_MANAGE));
  const groupLists = useOrganizationsGroups(
    organizations.map((organization) => organization.id),
    readsCatalog,
  );
  const groups = groupLists.flatMap((list) => list.data?.groups ?? []);
  const memberLists = useGroupMembers(groups.map((group) => group.id));
  const [defining, setDefining] = useState<RoleResponse | "new" | null>(null);
  const [deleting, setDeleting] = useState<RoleResponse | null>(null);
  const [giving, setGiving] = useState<{ kind: "user" | "group"; id: string } | "any" | null>(null);
  const [takingBack, setTakingBack] = useState<{
    binding: RoleBindingResponse;
    holder: string;
    scope: string;
  } | null>(null);

  if (!readsCatalog) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>Roles and who holds them are read with a person's or the operator's token.</Empty>
      </div>
    );
  }

  const roleList = roles.data?.roles ?? [];
  const bindingList = bindings.data?.bindings ?? [];
  const userList = users.data?.users ?? [];
  const members = new Map(
    groups.map((group, index) => [
      group.id,
      (memberLists[index]?.data?.members ?? []).map((user) => user.id),
    ]),
  );
  const directory: Directory = {
    roles: roleList,
    bindings: bindingList,
    groups,
    members,
    projects: allProjects,
    accounts: accounts.data?.accounts,
  };
  const choices: Choices = {
    roles: roleList,
    users: userList,
    groups,
    organizations,
    projects: allProjects,
    agents,
  };

  const userName = (id: string) =>
    userList.find((user) => user.id === id)?.name ?? `user ${id.slice(0, 8)}`;
  const groupName = (id: string) =>
    groups.find((group) => group.id === id)?.name ?? `group ${id.slice(0, 8)}`;
  const holderOf = (binding: RoleBindingResponse) =>
    binding.user_id
      ? userName(binding.user_id)
      : binding.group_id
        ? `${groupName(binding.group_id)} (group)`
        : "—";
  const scopeName = (scope: Scope | null) => {
    switch (scope?.kind) {
      case "deployment":
        return "the whole deployment";
      case "organization":
        return `${organizations.find((o) => o.id === scope.id)?.name ?? `organization ${scope.id.slice(0, 8)}`} and its projects`;
      case "project":
        return (
          allProjects.find((p) => p.id === scope.id)?.name ?? `project ${scope.id.slice(0, 8)}`
        );
      case "agent":
        return `agent ${agentName(scope.id)}`;
      default:
        return "—";
    }
  };
  const whyText = (why: Why) => {
    switch (why.kind) {
      case "everyone":
        return "everyone who signs in holds it";
      case "instance_admin":
        return "their account is an administrator's";
      case "project_owner":
        return "they own the project";
      case "binding":
        return `given${why.binding.created_by ? ` by ${userName(why.binding.created_by)}` : ""} ${age(why.binding.created_at)} ago`;
      case "group":
        return `through ${why.member.name}, in ${groupName(why.binding.group_id ?? "")}`;
    }
  };

  const gives = (role: RoleResponse) =>
    bindingList.filter((binding) => String(binding.role) === String(role.role)).length;
  const who = search.who ?? userList[0]?.id;
  const go = (next: Partial<AccessSearch>) =>
    void navigate({
      search: (previous: AccessSearch) => ({ ...previous, ...next }),
      replace: true,
    });

  return (
    <div className={PAGE}>
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Roles and access</h1>
          <p className="m-0 max-w-[62ch] text-sm text-muted-foreground">
            A role is a set of permissions; a binding gives it to a person or a group on an
            organization, a project, or an agent. Grants only add, so a refused request means no
            grant allows it.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {offers(ROLE_DEFINE) && (
            <Button size="lg" onClick={() => setDefining("new")}>
              <Plus className="size-4" aria-hidden /> Define role
            </Button>
          )}
          {offers(ROLE_GIVE) && (
            <Button variant="primary" size="lg" onClick={() => setGiving("any")}>
              Give role
            </Button>
          )}
        </div>
      </header>

      <Tabs value={search.tab} onValueChange={(tab) => go({ tab: tab as AccessTab })}>
        <TabsList aria-label="View" className="border-b border-border">
          {ACCESS_TABS.map((tab) => (
            <TabsTrigger key={tab.value} value={tab.value}>
              {tab.label}
            </TabsTrigger>
          ))}
        </TabsList>

        <TabsContent value="people" className="pt-4">
          <div className="mb-4 flex flex-wrap items-center gap-3">
            <label htmlFor="access-person" className="text-xs font-medium text-soft">
              What may
            </label>
            <Select
              id="access-person"
              value={who ?? ""}
              onChange={(event) => go({ who: event.target.value })}
              className="h-[34px] w-auto min-w-[220px] bg-panel text-[13px]"
            >
              {userList.map((user) => (
                <option key={user.id} value={user.id}>
                  {user.name}
                  {user.disabled_at ? " (disabled)" : ""}
                </option>
              ))}
            </Select>
            <span className="text-xs text-muted-foreground">do, and why</span>
            {who && offers(ROLE_GIVE) && (
              <Button size="lg" onClick={() => setGiving({ kind: "user", id: who })}>
                Give them a role
              </Button>
            )}
          </div>
          {who ? (
            <Person held={heldBy(who, directory)} scopeName={scopeName} whyText={whyText} />
          ) : (
            <Empty>{users.isPending ? "Reading the people…" : "No one yet."}</Empty>
          )}
          {!accounts.data && (
            <p className="m-0 mt-3 text-xs text-muted-foreground">
              Administrators' own grant shows only to an administrator, who reads the accounts.
            </p>
          )}
        </TabsContent>

        <TabsContent value="roles" className="pt-4">
          <Card className="overflow-hidden">
            <ul className="m-0 list-none divide-y divide-border/60 p-0">
              {roleList.map((role) => (
                <li key={String(role.role)} className="flex flex-col gap-2 px-4 py-3">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <span className="font-mono text-[13px] font-semibold">{role.name}</span>
                      <span className="ml-2 rounded-full border border-border-strong px-2 py-px text-xs text-muted-foreground">
                        {role.predefined ? "predefined" : "custom"}
                      </span>
                      <p className="m-0 mt-1 text-xs text-muted-foreground">
                        {role.description || "No description."} Held through {gives(role)} binding
                        {gives(role) === 1 ? "" : "s"}.
                      </p>
                    </div>
                    {!role.predefined && (offers(ROLE_EDIT) || offers(ROLE_DELETE)) && (
                      <DropdownMenu>
                        <DropdownMenuTrigger asChild>
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={`Actions for ${role.name}`}
                          >
                            <MoreHorizontal className="size-4" aria-hidden />
                          </Button>
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                          {offers(ROLE_EDIT) && (
                            <DropdownMenuItem onSelect={() => setDefining(role)}>
                              Edit…
                            </DropdownMenuItem>
                          )}
                          {offers(ROLE_DELETE) && (
                            <DropdownMenuItem onSelect={() => setDeleting(role)}>
                              Delete…
                            </DropdownMenuItem>
                          )}
                        </DropdownMenuContent>
                      </DropdownMenu>
                    )}
                  </div>
                  <ul className="m-0 flex list-none flex-wrap gap-1.5 p-0">
                    {role.permissions.map((permission) => (
                      <li
                        key={permission}
                        title={permission}
                        className="rounded-md bg-surface-2 px-2 py-0.5 text-xs text-soft"
                      >
                        {permissionLabel(permission)}
                      </li>
                    ))}
                  </ul>
                </li>
              ))}
            </ul>
            {roles.error ? (
              <Empty>Could not read the roles: {String(roles.error.message)}</Empty>
            ) : roles.isPending ? (
              <Empty>Reading the roles…</Empty>
            ) : null}
          </Card>
        </TabsContent>

        <TabsContent value="bindings" className="pt-4">
          <Card className="overflow-hidden">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[640px] border-collapse text-[13px]">
                <thead>
                  <tr className="border-b border-border text-left text-xs text-muted-foreground">
                    <th className="px-4 py-2.5 font-medium">Holder</th>
                    <th className="px-4 py-2.5 font-medium">Role</th>
                    <th className="px-4 py-2.5 font-medium">On</th>
                    <th className="px-4 py-2.5 font-medium">Given</th>
                    <th className="px-4 py-2.5">
                      <span className="sr-only">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {bindingList.map((binding) => (
                    <tr key={binding.id} className="border-b border-border/60 last:border-b-0">
                      <td className="px-4 py-2.5 font-medium">{holderOf(binding)}</td>
                      <td className="px-4 py-2.5 font-mono text-[12px] text-soft">
                        {binding.role_name}
                      </td>
                      <td className="px-4 py-2.5 text-soft">{scopeName(bindingScope(binding))}</td>
                      <td className="px-4 py-2.5 text-xs text-muted-foreground">
                        <span title={day(binding.created_at)}>
                          {age(binding.created_at)} ago
                          {binding.created_by ? ` by ${userName(binding.created_by)}` : ""}
                        </span>
                      </td>
                      <td className="px-4 py-2.5 text-right">
                        {offers(ROLE_TAKE_BACK) && (
                          <Button
                            variant="ghost"
                            size="lg"
                            aria-label={`Take ${binding.role_name} back from ${holderOf(binding)}`}
                            onClick={() =>
                              setTakingBack({
                                binding,
                                holder: holderOf(binding),
                                scope: scopeName(bindingScope(binding)),
                              })
                            }
                          >
                            Take back
                          </Button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            {bindings.error ? (
              <Empty>Could not read the bindings: {String(bindings.error.message)}</Empty>
            ) : bindings.isPending ? (
              <Empty>Reading the bindings…</Empty>
            ) : bindingList.length === 0 ? (
              <Empty>
                No role is given explicitly. Everyone holds viewer, and a project's owner holds
                owner on it.
              </Empty>
            ) : null}
          </Card>
        </TabsContent>
      </Tabs>

      <RoleDialog
        open={defining !== null}
        onOpenChange={(open) => !open && setDefining(null)}
        role={defining === "new" ? null : defining}
        roles={roleList}
      />
      <DeleteRoleDialog
        role={deleting}
        given={deleting ? gives(deleting) : 0}
        onOpenChange={(open) => !open && setDeleting(null)}
      />
      <GiveRoleDialog
        open={giving !== null}
        onOpenChange={(open) => !open && setGiving(null)}
        choices={choices}
        holder={giving && giving !== "any" ? giving : undefined}
      />
      <TakeBackDialog target={takingBack} onOpenChange={(open) => !open && setTakingBack(null)} />
    </div>
  );
}

/** What one person holds, and what each permission is allowed by. */
function Person({
  held,
  scopeName,
  whyText,
}: {
  held: Held[];
  scopeName: (scope: Scope | null) => string;
  whyText: (why: Why) => string;
}) {
  const rows = permissionRows(held);
  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
      <Card className="self-start overflow-hidden">
        <h2 className="m-0 border-b border-border px-4 py-2.5 text-xs font-semibold tracking-[0.06em] text-faint uppercase">
          Roles held
        </h2>
        <ul className="m-0 list-none divide-y divide-border/60 p-0">
          {held.map((grant, index) => (
            <li
              // A person may hold the same role twice, from two grants.
              // biome-ignore lint/suspicious/noArrayIndexKey: the list does not reorder
              key={index}
              className="flex flex-col gap-0.5 px-4 py-2.5"
            >
              <span className="text-[13px]">
                <span className="font-mono font-semibold">{grant.role.name}</span> on{" "}
                {scopeName(grant.scope)}
              </span>
              <span className="text-xs text-muted-foreground">{whyText(grant.why)}</span>
            </li>
          ))}
        </ul>
      </Card>
      <Card className="overflow-hidden">
        <h2 className="m-0 border-b border-border px-4 py-2.5 text-xs font-semibold tracking-[0.06em] text-faint uppercase">
          Permissions
        </h2>
        <ul className="m-0 list-none divide-y divide-border/60 p-0">
          {rows.map(({ permission, grants }) => (
            <li
              key={permission}
              data-allowed={grants.length > 0}
              className="flex flex-col gap-0.5 px-4 py-2 data-[allowed=false]:opacity-55"
            >
              <span className="flex items-baseline justify-between gap-3 text-[13px]">
                <span title={permission}>{permissionLabel(permission)}</span>
                <span className="text-xs text-muted-foreground">
                  {grants.length > 0 ? "allowed" : "no grant allows it"}
                </span>
              </span>
              {grants.map((grant, index) => (
                <span
                  // biome-ignore lint/suspicious/noArrayIndexKey: the list does not reorder
                  key={index}
                  className="text-xs text-muted-foreground"
                >
                  {grant.role.name} on {scopeName(grant.scope)}: {whyText(grant.why)}
                </span>
              ))}
            </li>
          ))}
        </ul>
      </Card>
    </div>
  );
}
