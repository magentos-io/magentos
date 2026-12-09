/**
 * What the Members & groups page derives from the API's answers: the group
 * tree of an organization, the people a group shows, and the invitations a
 * pasted list of addresses makes. The API decides; these only arrange.
 */
import type { AccountResponse } from "@/gen/AccountResponse";
import type { AccountStatus } from "@/gen/AccountStatus";
import type { GroupResponse } from "@/gen/GroupResponse";
import type { UserResponse } from "@/gen/UserResponse";

/** A group in the tree, with how deep it sits and the names above it. */
export type GroupNode = {
  group: GroupResponse;
  depth: number;
  /** Names of its ancestors, outermost first. */
  ancestors: string[];
};

/** The groups depth first, siblings by name. A group whose parent is not
 * listed sits at the top, so none is lost. */
export function groupTree(groups: readonly GroupResponse[]): GroupNode[] {
  const ids = new Set(groups.map((group) => group.id));
  const children = new Map<string | null, GroupResponse[]>();
  for (const group of groups) {
    const parent =
      group.parent_group_id && ids.has(group.parent_group_id) ? group.parent_group_id : null;
    children.set(parent, [...(children.get(parent) ?? []), group]);
  }
  const out: GroupNode[] = [];
  const visit = (parent: string | null, depth: number, ancestors: string[]) => {
    const siblings = [...(children.get(parent) ?? [])].sort((a, b) => a.name.localeCompare(b.name));
    for (const group of siblings) {
      out.push({ group, depth, ancestors });
      visit(group.id, depth + 1, [...ancestors, group.name]);
    }
  };
  visit(null, 0, []);
  return out;
}

/** `id` and every group nested under it. */
export function subtree(groups: readonly GroupResponse[], id: string): Set<string> {
  const found = new Set([id]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const group of groups) {
      if (group.parent_group_id && found.has(group.parent_group_id) && !found.has(group.id)) {
        found.add(group.id);
        grew = true;
      }
    }
  }
  return found;
}

/** Where a group may move: any group outside its own subtree. */
export function moveTargets(groups: readonly GroupResponse[], id: string): GroupNode[] {
  const own = subtree(groups, id);
  return groupTree(groups).filter((node) => !own.has(node.group.id));
}

/** Where a person stands, with the time it began. */
export type PersonStatus = { status: AccountStatus; since: string | null };

/** The account's status when the caller may read accounts; otherwise what
 * the control plane's copy tells: disabled or not. */
export function personStatus(
  user: UserResponse,
  account: AccountResponse | undefined,
): PersonStatus {
  if (account) {
    const since =
      account.status === "disabled"
        ? account.disabled_at
        : account.status === "active"
          ? account.activated_at
          : account.created_at;
    return { status: account.status, since };
  }
  return user.disabled_at
    ? { status: "disabled", since: user.disabled_at }
    : { status: "active", since: null };
}

/** One row of the member table. */
export type MemberRow = {
  user: UserResponse;
  /** The groups shown that hold the person directly, outermost first. */
  groups: GroupResponse[];
  status: PersonStatus;
};

/**
 * The people a selection shows. `members` maps each group to its direct
 * members. `selected` null is everyone the deployment knows; otherwise the
 * selected group, and with `nested` every group under it too.
 */
export function memberRows({
  users,
  groups,
  members,
  accounts,
  selected,
  nested,
}: {
  users: readonly UserResponse[];
  groups: readonly GroupResponse[];
  members: ReadonlyMap<string, readonly string[]>;
  accounts: readonly AccountResponse[] | undefined;
  selected: string | null;
  nested: boolean;
}): MemberRow[] {
  const order = groupTree(groups).map((node) => node.group);
  const shown =
    selected === null
      ? new Set(order.map((g) => g.id))
      : nested
        ? subtree(groups, selected)
        : new Set([selected]);
  const byUser = new Map<string, GroupResponse[]>();
  for (const group of order) {
    if (!shown.has(group.id)) continue;
    for (const userId of members.get(group.id) ?? []) {
      byUser.set(userId, [...(byUser.get(userId) ?? []), group]);
    }
  }
  const account = new Map((accounts ?? []).map((a) => [a.id, a]));
  return users
    .filter((user) => selected === null || byUser.has(user.id))
    .map((user) => ({
      user,
      groups: byUser.get(user.id) ?? [],
      status: personStatus(user, account.get(user.id)),
    }))
    .sort((a, b) => a.user.name.localeCompare(b.user.name));
}

/** One person to invite. */
export type Invite = { email: string; displayName: string };

/**
 * The invitations a pasted list makes: addresses one per line or separated
 * by commas or semicolons, each bare or as `Name <address>`. A bare address
 * takes its local part as the display name, which the person or an operator
 * can change later. Repeats count once; what is not an address is returned
 * as a problem, and the API checks the rest again.
 */
export function parseInvites(text: string): { invites: Invite[]; problems: string[] } {
  const invites: Invite[] = [];
  const problems: string[] = [];
  const seen = new Set<string>();
  for (const raw of text.split(/[\n,;]/)) {
    const entry = raw.trim();
    if (!entry) continue;
    const named = /^(.*?)\s*<([^<>]+)>$/.exec(entry);
    const email = (named ? (named[2] ?? "") : entry).trim().toLowerCase();
    if (!looksLikeEmail(email)) {
      problems.push(entry);
      continue;
    }
    if (seen.has(email)) continue;
    seen.add(email);
    const name = named?.[1]?.trim().replace(/^"(.*)"$/, "$1");
    invites.push({ email, displayName: name || email.slice(0, email.indexOf("@")) });
  }
  return { invites, problems };
}

/** The shape `normalize_email` accepts: one `@`, a dotted domain, no spaces. */
function looksLikeEmail(email: string): boolean {
  const at = email.indexOf("@");
  if (at <= 0 || email.indexOf("@", at + 1) !== -1 || /\s/.test(email)) return false;
  const domain = email.slice(at + 1);
  return domain.includes(".") && !domain.startsWith(".") && !domain.endsWith(".");
}
