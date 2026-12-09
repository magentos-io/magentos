/**
 * The writes on a person: adding them to a group (safe: the toast offers
 * undo), removing them from one (confirm), and disabling their account
 * (destructive: nothing enables it again).
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { scopes } from "@/api/queries";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "@/components/operations/OperationDialog";
import {
  AlertDialogDescription,
  AlertDialogTitle,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import { Select } from "@/components/ui/input";
import { disableAccountCommand, groupMemberCommand } from "@/domain/commands";
import type { AccountResponse } from "@/gen/AccountResponse";
import type { GroupMemberResponse } from "@/gen/GroupMemberResponse";
import type { GroupResponse } from "@/gen/GroupResponse";
import { ACCOUNT_DISABLE, GROUP_MEMBER_ADD, GROUP_MEMBER_REMOVE } from "@/gen/ops";
import type { UserResponse } from "@/gen/UserResponse";

const memberPath = (groupId: string, userId: string) => `/v1/groups/${groupId}/members/${userId}`;

/** `PUT` the membership under a fresh key; adding one twice changes nothing. */
export const addMember = (groupId: string, userId: string, key?: string) =>
  api.put<GroupMemberResponse>(
    memberPath(groupId, userId),
    undefined,
    key ?? newIdempotencyKey(GROUP_MEMBER_ADD.id),
  );

/** Picks people outside the group and adds each at once. */
export function AddMemberDialog({
  group,
  candidates,
  open,
  onOpenChange,
}: {
  group: GroupResponse;
  /** People not in the group yet. */
  candidates: UserResponse[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <AddMember group={group} candidates={candidates} onDone={() => onOpenChange(false)} />
      </DialogContent>
    </Dialog>
  );
}

function AddMember({
  group,
  candidates,
  onDone,
}: {
  group: GroupResponse;
  candidates: UserResponse[];
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [userId, setUserId] = useState("");
  const [key] = useState(() => newIdempotencyKey(GROUP_MEMBER_ADD.id));
  const person = candidates.find((candidate) => candidate.id === userId);
  const refresh = () => queryClient.invalidateQueries({ queryKey: scopes.groups });
  const add = useMutation({
    mutationFn: () => addMember(group.id, userId, key),
    onSuccess: () => {
      void refresh();
      toast.success(`${person?.name ?? "They"} joined ${group.name}`, {
        action: {
          label: "Undo",
          onClick: () =>
            void api
              .delete(memberPath(group.id, userId), newIdempotencyKey(GROUP_MEMBER_REMOVE.id))
              .then(refresh)
              .catch((error) => toast.error(describeError(error))),
        },
      });
      onDone();
    },
  });

  return (
    <>
      <DialogTitle>Add to {group.name}</DialogTitle>
      <DialogDescription>
        They join this group only; the groups above it list them with nested groups shown.
      </DialogDescription>
      {candidates.length === 0 ? (
        <p className="m-0 text-xs text-muted-foreground">
          Everyone the deployment knows is in this group already. Invite people first.
        </p>
      ) : (
        <label className="flex flex-col gap-1.5 text-xs text-soft">
          <span className="font-medium">Person</span>
          <Select
            value={userId}
            onChange={(event) => setUserId(event.target.value)}
            disabled={add.isPending || add.isError}
            className="h-[34px] bg-panel text-[13px]"
          >
            <option value="">Choose someone</option>
            {candidates.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
                {candidate.email ? ` · ${candidate.email}` : ""}
              </option>
            ))}
          </Select>
        </label>
      )}
      <CommandLine>{groupMemberCommand("add", group.id, userId || "<user-id>")}</CommandLine>
      <OperationError call={add} />
      <OperationFooter
        call={add}
        onConfirm={() => add.mutate()}
        label="Add to group"
        retryLabel="Retry add"
        variant="primary"
        disabled={!userId}
        plain
      />
    </>
  );
}

/** Ends one direct membership. */
export function RemoveMemberDialog({
  target,
  onOpenChange,
}: {
  target: { user: UserResponse; group: GroupResponse } | null;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={target !== null} onOpenChange={onOpenChange}>
      {(done) => target && <RemoveMember user={target.user} group={target.group} onDone={done} />}
    </OperationDialog>
  );
}

function RemoveMember({
  user,
  group,
  onDone,
}: {
  user: UserResponse;
  group: GroupResponse;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [key] = useState(() => newIdempotencyKey(GROUP_MEMBER_REMOVE.id));
  const remove = useMutation({
    mutationFn: () => api.delete<GroupMemberResponse>(memberPath(group.id, user.id), key),
    onSuccess: () => {
      toast.success(`${user.name} left ${group.name}`);
      void queryClient.invalidateQueries({ queryKey: scopes.groups });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>
        Remove {user.name} from {group.name}?
      </AlertDialogTitle>
      <AlertDialogDescription>
        Their account stays, and so do their other memberships.
      </AlertDialogDescription>
      <CommandLine>{groupMemberCommand("remove", group.id, user.id)}</CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Remove from group"
        retryLabel="Retry remove"
        variant="danger"
      />
    </>
  );
}

/** Stops every sign-in of a person, for good. */
export function DisableAccountDialog({
  user,
  onOpenChange,
}: {
  user: UserResponse | null;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={user !== null} onOpenChange={onOpenChange} destructive>
      {(done) => user && <DisableAccount user={user} onDone={done} />}
    </OperationDialog>
  );
}

function DisableAccount({ user, onDone }: { user: UserResponse; onDone: () => void }) {
  const queryClient = useQueryClient();
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(ACCOUNT_DISABLE.id));
  const expected = user.email ?? user.name;
  const disable = useMutation({
    mutationFn: () =>
      api.post<AccountResponse>(`/identity/v1/users/${user.id}/disable`, undefined, key),
    onSuccess: () => {
      toast.success(`${user.name} can no longer sign in`);
      void queryClient.invalidateQueries({ queryKey: scopes.users });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Disable {user.name}'s account?</AlertDialogTitle>
      <AlertDialogDescription>
        Every sign-in stops now, and nothing enables the account again. The history it wrote and its
        group memberships stay.
      </AlertDialogDescription>
      <TypedConfirmation expected={expected} value={typed} onChange={setTyped} />
      <CommandLine>{disableAccountCommand(user.id)}</CommandLine>
      <OperationError call={disable} />
      <OperationFooter
        call={disable}
        onConfirm={() => disable.mutate()}
        label="Disable account"
        retryLabel="Retry disable"
        variant="danger-solid"
        disabled={typed !== expected}
      />
    </>
  );
}
