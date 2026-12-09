/**
 * Members & groups of the organization the console shows: its group tree,
 * the people of the selected group (with its nested groups, or not), and the
 * forms that invite people, shape the tree, and change memberships. Reading
 * needs the catalog; every write is an administrator's, as the API rules.
 */
import { FolderTree, MoreHorizontal, Plus, Users } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useAccounts, useGroupMembers, useGroups, useUsers } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty } from "@/components/ui/empty";
import { age, day } from "@/domain/format";
import { groupTree, type MemberRow, memberRows, subtree } from "@/domain/members";
import { initials } from "@/domain/organizations";
import type { AccountStatus } from "@/gen/AccountStatus";
import type { GroupResponse } from "@/gen/GroupResponse";
import {
  ACCOUNT_DISABLE,
  CATALOG_CREATE,
  CATALOG_DELETE,
  CATALOG_MOVE,
  CATALOG_RENAME,
  GROUP_MEMBER_ADD,
  GROUP_MEMBER_REMOVE,
} from "@/gen/ops";
import type { UserResponse } from "@/gen/UserResponse";
import { cn } from "@/lib/utils";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import {
  DeleteGroupDialog,
  MoveGroupDialog,
  NewGroupDialog,
  RenameGroupDialog,
} from "./GroupDialogs";
import { InvitePanel } from "./InvitePanel";
import { AddMemberDialog, DisableAccountDialog, RemoveMemberDialog } from "./MemberDialogs";

const STATUS: Record<AccountStatus, { label: string; className: string }> = {
  active: { label: "active", className: "border-status-done/40 text-status-done" },
  invited: { label: "invited", className: "border-status-claimed/40 text-status-claimed" },
  disabled: { label: "disabled", className: "border-border-strong text-muted-foreground" },
};

/** What the "since" column says for each status. */
const SINCE: Record<AccountStatus, string> = {
  active: "signed in first",
  invited: "invited",
  disabled: "disabled",
};

type GroupDialog = "new" | "rename" | "move" | "delete" | "add" | null;

export function MembersPage() {
  const { organization, organizations, setOrganization, readsCatalog, can, offers } =
    useWorkspace();
  const admin = can(CATALOG_MANAGE);
  const groups = useGroups(organization?.id ?? null);
  const list = groups.data?.groups ?? [];
  const nodes = groupTree(list);
  const members = useGroupMembers(nodes.map((node) => node.group.id));
  const users = useUsers(readsCatalog);
  const accounts = useAccounts(admin);
  const [selected, setSelected] = useState<string | null>(null);
  const [nested, setNested] = useState(true);
  const [inviting, setInviting] = useState(false);
  const [dialog, setDialog] = useState<GroupDialog>(null);
  const [removing, setRemoving] = useState<{ user: UserResponse; group: GroupResponse } | null>(
    null,
  );
  const [disabling, setDisabling] = useState<UserResponse | null>(null);

  if (!readsCatalog) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Members and groups are read with a person's or the operator's token.</Empty>
      </div>
    );
  }
  if (!organization) {
    return (
      <div className="flex flex-col items-center gap-3 px-[22px] py-10">
        <Empty className="py-0">
          {organizations.length === 0
            ? "No organization yet: groups belong to one. Create it with magentos organizations create."
            : "Groups belong to one organization. Pick the one to show."}
        </Empty>
        <div className="flex flex-wrap justify-center gap-2">
          {organizations.map((candidate) => (
            <Button key={candidate.id} size="lg" onClick={() => setOrganization(candidate.id)}>
              {candidate.name}
            </Button>
          ))}
        </div>
      </div>
    );
  }

  const group = list.find((candidate) => candidate.id === selected) ?? null;
  const node = nodes.find((candidate) => candidate.group.id === group?.id);
  const membersOf = new Map(
    nodes.map((candidate, index) => [
      candidate.group.id,
      (members[index]?.data?.members ?? []).map((user) => user.id),
    ]),
  );
  const membersLoading = members.some((query) => query.isPending);
  const rows = memberRows({
    users: users.data?.users ?? [],
    groups: list,
    members: membersOf,
    accounts: accounts.data?.accounts,
    selected: group?.id ?? null,
    nested,
  });
  const own = group ? subtree(list, group.id) : new Set<string>();
  const direct = new Set(group ? (membersOf.get(group.id) ?? []) : []);
  const memberships = [...own].reduce((sum, id) => sum + (membersOf.get(id)?.length ?? 0), 0);
  const candidates = (users.data?.users ?? []).filter(
    (user) => !direct.has(user.id) && !user.disabled_at,
  );
  const loading = users.isPending || groups.isPending || membersLoading;
  const error = users.error ?? groups.error ?? members.find((query) => query.error)?.error;

  const count = (id: string) => {
    const ids = new Set<string>();
    for (const groupId of nested ? subtree(list, id) : [id]) {
      for (const userId of membersOf.get(groupId) ?? []) ids.add(userId);
    }
    return members[nodes.findIndex((candidate) => candidate.group.id === id)]?.isPending
      ? "…"
      : String(ids.size);
  };

  return (
    <div className="flex min-h-full flex-col">
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-border px-[22px] pt-[18px] pb-4">
        <div className="min-w-0">
          <div className="mb-1 text-xs text-muted-foreground">{organization.name}</div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Members &amp; groups</h1>
        </div>
        <div className="flex flex-wrap gap-2">
          {offers(CATALOG_CREATE) && (
            <Button size="lg" onClick={() => setDialog("new")}>
              <Plus className="size-4" aria-hidden /> New group
            </Button>
          )}
          {offers(CATALOG_CREATE) && (
            <Button variant="primary" size="lg" onClick={() => setInviting(true)}>
              Invite people
            </Button>
          )}
        </div>
      </header>

      <div className="flex flex-1 flex-col lg:flex-row">
        <nav
          aria-label="Groups"
          className="flex flex-col gap-0.5 border-b border-border p-3 lg:w-[260px] lg:flex-none lg:border-r lg:border-b-0"
        >
          <div className="px-2 pb-2 text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
            Groups
          </div>
          <GroupButton
            active={group === null}
            depth={0}
            icon={<Users className="size-3.5" aria-hidden />}
            name="Everyone"
            count={users.data ? String(users.data.users.length) : "…"}
            onClick={() => setSelected(null)}
          />
          {nodes.map((candidate) => (
            <GroupButton
              key={candidate.group.id}
              active={candidate.group.id === group?.id}
              depth={candidate.depth}
              icon={<FolderTree className="size-3.5" aria-hidden />}
              name={candidate.group.name}
              count={count(candidate.group.id)}
              onClick={() => setSelected(candidate.group.id)}
            />
          ))}
          {groups.isSuccess && nodes.length === 0 && (
            <p className="m-0 px-2 py-2 text-xs text-muted-foreground">
              No group yet.{" "}
              {offers(CATALOG_CREATE) && (
                <button
                  type="button"
                  className="cursor-pointer border-0 bg-transparent p-0 text-link underline-offset-2 hover:underline"
                  onClick={() => setDialog("new")}
                >
                  Create the first
                </button>
              )}
            </p>
          )}
        </nav>

        <main className="min-w-0 flex-1 px-[22px] pt-5 pb-10">
          <div className="mb-4 flex flex-wrap items-end justify-between gap-4">
            <div className="min-w-0">
              <div className="mb-1 font-mono text-xs text-muted-foreground">
                {[organization.name, ...(node?.ancestors ?? [])].join(" / ")}
                {group ? " /" : ""}
              </div>
              <h2 className="m-0 text-base font-semibold">{group?.name ?? "Everyone"}</h2>
              {!group && (
                <p className="m-0 mt-1 text-xs text-muted-foreground">
                  Every person the deployment knows, in a group of {organization.name} or not.
                </p>
              )}
            </div>
            {group && (
              <div className="flex flex-wrap items-center gap-2">
                <label className="inline-flex min-h-8 cursor-pointer items-center gap-2 text-xs text-soft">
                  <input
                    type="checkbox"
                    checked={nested}
                    onChange={(event) => setNested(event.target.checked)}
                    className="size-4 accent-[var(--primary)]"
                  />
                  Include nested groups
                </label>
                {offers(GROUP_MEMBER_ADD) && (
                  <Button size="lg" onClick={() => setDialog("add")}>
                    Add people
                  </Button>
                )}
                {offers(CATALOG_RENAME) && (
                  <Button size="lg" onClick={() => setDialog("rename")}>
                    Rename
                  </Button>
                )}
                {offers(CATALOG_MOVE) && (
                  <Button size="lg" onClick={() => setDialog("move")}>
                    Move…
                  </Button>
                )}
                {offers(CATALOG_DELETE) && (
                  <Button variant="danger" size="lg" onClick={() => setDialog("delete")}>
                    Delete
                  </Button>
                )}
              </div>
            )}
          </div>

          <Card className="overflow-hidden">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[620px] border-collapse text-[13px]">
                <thead>
                  <tr className="border-b border-border text-left text-xs text-muted-foreground">
                    <th className="px-4 py-2.5 font-medium">Person</th>
                    <th className="px-4 py-2.5 font-medium">Account</th>
                    <th className="px-4 py-2.5 font-medium">Member of</th>
                    <th className="px-4 py-2.5 font-medium">Since</th>
                    <th className="px-4 py-2.5">
                      <span className="sr-only">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <Row
                      key={row.user.id}
                      row={row}
                      group={group}
                      direct={direct.has(row.user.id)}
                      canRemove={offers(GROUP_MEMBER_REMOVE)}
                      canDisable={offers(ACCOUNT_DISABLE)}
                      onRemove={(from) => setRemoving({ user: row.user, group: from })}
                      onDisable={() => setDisabling(row.user)}
                    />
                  ))}
                </tbody>
              </table>
            </div>
            {error ? (
              <Empty>Could not read the members: {String(error.message)}</Empty>
            ) : loading ? (
              <Empty>Reading the members…</Empty>
            ) : rows.length === 0 ? (
              <Empty>
                {group
                  ? nested
                    ? `No one in ${group.name} or the groups under it.`
                    : `No one in ${group.name} directly. Include nested groups to see theirs.`
                  : "No one yet. Invite people to give them an account."}
              </Empty>
            ) : null}
          </Card>
          <p className="m-0 mt-3 text-xs leading-[18px] text-muted-foreground">
            Removing someone from a group keeps their account. Disabling an account stops every
            sign-in and keeps the history it wrote.
            {!admin && " Changes need an administrator."}
          </p>
        </main>

        {inviting && (
          <InvitePanel
            organizationName={organization.name}
            nodes={nodes}
            group={group?.id ?? null}
            users={users.data?.users ?? []}
            onClose={() => setInviting(false)}
          />
        )}
      </div>

      <NewGroupDialog
        organization={organization}
        groups={list}
        parent={group?.id ?? null}
        open={dialog === "new"}
        onOpenChange={(open) => setDialog(open ? "new" : null)}
        onCreated={(created) => setSelected(created.id)}
      />
      {group && (
        <>
          <AddMemberDialog
            group={group}
            candidates={candidates}
            open={dialog === "add"}
            onOpenChange={(open) => setDialog(open ? "add" : null)}
          />
          <RenameGroupDialog
            group={group}
            open={dialog === "rename"}
            onOpenChange={(open) => setDialog(open ? "rename" : null)}
          />
          <MoveGroupDialog
            group={group}
            groups={list}
            open={dialog === "move"}
            onOpenChange={(open) => setDialog(open ? "move" : null)}
          />
          <DeleteGroupDialog
            group={group}
            nested={own.size - 1}
            members={membersLoading ? null : memberships}
            open={dialog === "delete"}
            onOpenChange={(open) => setDialog(open ? "delete" : null)}
            onDeleted={() => setSelected(group.parent_group_id)}
          />
        </>
      )}
      <RemoveMemberDialog target={removing} onOpenChange={(open) => !open && setRemoving(null)} />
      <DisableAccountDialog user={disabling} onOpenChange={(open) => !open && setDisabling(null)} />
    </div>
  );
}

function GroupButton({
  active,
  depth,
  icon,
  name,
  count,
  onClick,
}: {
  active: boolean;
  depth: number;
  icon: ReactNode;
  name: string;
  count: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      aria-current={active ? "true" : undefined}
      onClick={onClick}
      style={{ paddingLeft: 8 + depth * 16 }}
      className={cn(
        "flex h-8 w-full cursor-pointer items-center gap-2 rounded-md border-0 pr-2 text-left text-[13px]",
        active
          ? "bg-selected text-foreground"
          : "bg-transparent text-soft hover:bg-surface-2 hover:text-foreground",
      )}
    >
      {icon}
      <span className="min-w-0 flex-1 truncate">{name}</span>
      <span className="text-xs text-muted-foreground">{count}</span>
    </button>
  );
}

function Row({
  row,
  group,
  direct,
  canRemove,
  canDisable,
  onRemove,
  onDisable,
}: {
  row: MemberRow;
  group: GroupResponse | null;
  /** Whether the person is a direct member of the selected group. */
  direct: boolean;
  canRemove: boolean;
  canDisable: boolean;
  onRemove: (from: GroupResponse) => void;
  onDisable: () => void;
}) {
  const { user, status } = row;
  const tone = STATUS[status.status];
  // In a group, removing ends the membership that puts them there: the
  // selected group's, else the nested one's.
  const from = group && (direct ? group : row.groups[0]);
  const actions = [
    ...(canRemove && from
      ? [{ label: `Remove from ${from.name}`, run: () => onRemove(from) }]
      : []),
    ...(canDisable && status.status !== "disabled"
      ? [{ label: "Disable account…", run: onDisable }]
      : []),
  ];
  return (
    <tr className="border-b border-border/60 last:border-b-0">
      <td className="px-4 py-2.5">
        <div className="flex items-center gap-2.5">
          <span
            aria-hidden
            className="flex size-[30px] flex-none items-center justify-center rounded-full border border-border-strong bg-surface-2 text-[11px] font-semibold text-soft"
          >
            {initials(user.name)}
          </span>
          <span className="flex min-w-0 flex-col">
            <span className="truncate font-medium">{user.name}</span>
            <span className="truncate text-xs text-muted-foreground">
              {user.email ?? "no email"}
            </span>
          </span>
        </div>
      </td>
      <td className="px-4 py-2.5">
        <span
          className={cn(
            "inline-block rounded-full border px-2 py-px text-xs font-medium",
            tone.className,
          )}
        >
          {tone.label}
        </span>
      </td>
      <td className="px-4 py-2.5 font-mono text-[12px] text-soft">
        {row.groups.length ? row.groups.map((g) => g.name).join(", ") : "—"}
      </td>
      <td className="px-4 py-2.5 text-xs text-muted-foreground">
        {status.since ? (
          <span title={day(status.since)}>
            {SINCE[status.status]} {age(status.since)} ago
          </span>
        ) : (
          "—"
        )}
      </td>
      <td className="px-4 py-2.5 text-right">
        {actions.length > 0 && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon" aria-label={`Actions for ${user.name}`}>
                <MoreHorizontal className="size-4" aria-hidden />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {actions.map((action) => (
                <DropdownMenuItem key={action.label} onSelect={action.run}>
                  {action.label}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </td>
    </tr>
  );
}
