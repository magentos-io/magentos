/**
 * Invites people by email (`POST /identity/v1/users`) and, when a group is
 * picked, adds each to it (`PUT /v1/groups/{id}/members/{user}`).
 *
 * The identity service owns accounts; the control plane's copy of a new one
 * follows from its event within seconds, and until then adding it to a group
 * answers `404`. The panel retries that add a few times under the same key,
 * which is safe: a failed add writes nothing. Each address keeps its keys
 * across retries of the panel, so sending again never invites twice.
 */
import { useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useState } from "react";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { scopes } from "@/api/queries";
import { CommandLine } from "@/components/operations/OperationDialog";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { groupMemberCommand, inviteCommand } from "@/domain/commands";
import { type GroupNode, type Invite, parseInvites } from "@/domain/members";
import type { AccountResponse } from "@/gen/AccountResponse";
import { CATALOG_CREATE, GROUP_MEMBER_ADD } from "@/gen/ops";
import type { UserResponse } from "@/gen/UserResponse";
import { cn } from "@/lib/utils";
import { addMember } from "./MemberDialogs";

/** How often, and how far apart, adding a new account to a group is tried. */
const ADD_ATTEMPTS = 8;
const ADD_DELAY_MS = 750;

type Outcome =
  | { state: "sending" }
  | { state: "done"; text: string }
  | { state: "failed"; text: string };

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function InvitePanel({
  organizationName,
  nodes,
  group: initialGroup,
  users,
  onClose,
}: {
  organizationName: string;
  nodes: GroupNode[];
  /** The group selected on the page, which the panel offers first. */
  group: string | null;
  users: readonly UserResponse[];
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const [text, setText] = useState("");
  const [group, setGroup] = useState(initialGroup ?? "");
  const [outcomes, setOutcomes] = useState<Record<string, Outcome>>({});
  // One invite key and one add key per address and group, kept for retries.
  const [keys] = useState(() => new Map<string, string>());
  const keyFor = (name: string, operation: string) => {
    const existing = keys.get(name);
    if (existing) return existing;
    const key = newIdempotencyKey(operation);
    keys.set(name, key);
    return key;
  };
  const { invites, problems } = parseInvites(text);
  const sending = Object.values(outcomes).some((outcome) => outcome.state === "sending");
  const groupName = nodes.find((node) => node.group.id === group)?.group.name;

  const settle = (email: string, outcome: Outcome) =>
    setOutcomes((current) => ({ ...current, [email]: outcome }));

  const join = async (userId: string) => {
    const key = keyFor(`add:${group}:${userId}`, GROUP_MEMBER_ADD.id);
    for (let attempt = 1; ; attempt += 1) {
      try {
        await addMember(group, userId, key);
        return;
      } catch (error) {
        const copyPending = error instanceof ApiError && error.code === "NOT_FOUND";
        if (!copyPending || attempt >= ADD_ATTEMPTS) throw error;
        await wait(ADD_DELAY_MS * attempt);
      }
    }
  };

  const inviteOne = async ({ email, displayName }: Invite) => {
    if (outcomes[email]?.state === "done") return;
    settle(email, { state: "sending" });
    let userId: string;
    let invited = true;
    try {
      const account = await api.post<AccountResponse>(
        "/identity/v1/users",
        { email, display_name: displayName },
        keyFor(`invite:${email}`, CATALOG_CREATE.id),
      );
      userId = account.id;
    } catch (error) {
      // An address that has an account already: add that person instead.
      const known = users.find((user) => user.email === email);
      if (!(error instanceof ApiError && error.code === "CONFLICT" && known)) {
        settle(email, { state: "failed", text: describeError(error) });
        return;
      }
      userId = known.id;
      invited = false;
    }
    if (group) {
      try {
        await join(userId);
      } catch (error) {
        settle(email, {
          state: "failed",
          text: `${invited ? "Invited, but not" : "Has an account; not"} added to ${groupName}: ${describeError(error)}`,
        });
        return;
      }
    }
    settle(email, {
      state: "done",
      text: [invited ? "Invited" : "Has an account", group && `in ${groupName}`]
        .filter(Boolean)
        .join(", "),
    });
  };

  const send = async () => {
    await Promise.all(invites.map(inviteOne));
    void queryClient.invalidateQueries({ queryKey: scopes.users });
    void queryClient.invalidateQueries({ queryKey: scopes.groups });
  };

  const pending = invites.filter((invite) => outcomes[invite.email]?.state !== "done");
  const label =
    pending.length === 0
      ? "Send invitations"
      : `Send ${pending.length} invitation${pending.length === 1 ? "" : "s"}`;

  return (
    <aside
      aria-label="Invite people"
      className="flex w-full flex-col gap-5 border-border bg-panel p-5 lg:w-[360px] lg:flex-none lg:border-l"
    >
      <div className="flex items-center justify-between">
        <h2 className="m-0 text-[15px] font-semibold">Invite people</h2>
        <Button variant="ghost" size="icon" aria-label="Close" onClick={onClose}>
          <X className="size-4" aria-hidden />
        </Button>
      </div>

      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span className="font-medium">Emails</span>
        <textarea
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setOutcomes({});
          }}
          readOnly={sending}
          rows={5}
          placeholder={"bob@example.com\nChloé Diallo <chloe@example.com>"}
          className="min-h-24 resize-y rounded-md border border-border bg-background px-2.5 py-2 font-mono text-[12px] leading-[18px] text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        />
        <span className="leading-[18px] text-faint">
          One per line or comma-separated, bare or as{" "}
          <span className="font-mono">Name &lt;address&gt;</span>. Each becomes an invited account,
          which turns active on its first sign-in through your identity provider.
        </span>
      </label>
      {problems.length > 0 && (
        <p role="alert" className="m-0 text-xs text-destructive">
          Not an address: {problems.join(", ")}
        </p>
      )}

      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span className="font-medium">Add to group</span>
        <Select
          value={group}
          onChange={(event) => {
            setGroup(event.target.value);
            setOutcomes({});
          }}
          disabled={sending}
          className="h-[34px] bg-background text-[13px]"
        >
          <option value="">No group</option>
          {nodes.map((node) => (
            <option key={node.group.id} value={node.group.id}>
              {[...node.ancestors, node.group.name].join(" / ")}
            </option>
          ))}
        </Select>
        <span className="leading-[18px] text-faint">
          Groups of {organizationName}. A new account reads only until organization roles exist.
        </span>
      </label>

      {invites.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-1.5 p-0 text-xs">
          {invites.map((invite) => {
            const outcome = outcomes[invite.email];
            return (
              <li key={invite.email} className="flex flex-col gap-0.5">
                <span className="flex items-baseline justify-between gap-2">
                  <span className="truncate">
                    {invite.displayName}{" "}
                    <span className="font-mono text-muted-foreground">{invite.email}</span>
                  </span>
                  {outcome && (
                    <span
                      className={cn(
                        "flex-none",
                        outcome.state === "failed"
                          ? "text-destructive"
                          : outcome.state === "done"
                            ? "text-status-done"
                            : "text-muted-foreground",
                      )}
                    >
                      {outcome.state === "sending"
                        ? "Sending…"
                        : outcome.state === "done"
                          ? "Done"
                          : "Failed"}
                    </span>
                  )}
                </span>
                {outcome && outcome.state !== "sending" && (
                  <span className={outcome.state === "failed" ? "text-destructive" : "text-faint"}>
                    {outcome.text}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <div className="mt-auto flex flex-col gap-2.5">
        <Button
          variant="primary"
          size="lg"
          disabled={pending.length === 0 || problems.length > 0 || sending}
          onClick={() => void send()}
        >
          {label}
        </Button>
        {invites[0] && (
          <CommandLine>
            {inviteCommand(invites[0].email, invites[0].displayName)}
            {group ? ` && ${groupMemberCommand("add", group, "<user-id>")}` : ""}
          </CommandLine>
        )}
      </div>
    </aside>
  );
}
