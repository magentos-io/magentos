/**
 * The writes on a group: create, rename, move, and delete. Each dialog makes
 * one idempotency key when it opens and reuses it on every retry.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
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
import { Input, Select } from "@/components/ui/input";
import {
  createGroupCommand,
  deleteGroupCommand,
  moveGroupCommand,
  renameGroupCommand,
} from "@/domain/commands";
import { type GroupNode, groupTree, moveTargets } from "@/domain/members";
import { nameProblem } from "@/domain/project-settings";
import type { DeleteResourceResponse } from "@/gen/DeleteResourceResponse";
import type { GroupResponse } from "@/gen/GroupResponse";
import { CATALOG_CREATE, CATALOG_DELETE, CATALOG_MOVE, CATALOG_RENAME } from "@/gen/ops";

const field = "flex flex-col gap-1.5 text-xs text-soft";
const control = "h-[34px] bg-panel text-[13px]";

/** A parent picker: the top of the organization, or one of `nodes`. */
function ParentSelect({
  id,
  nodes,
  value,
  onChange,
  disabled,
}: {
  id: string;
  nodes: GroupNode[];
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
}) {
  return (
    <Select
      id={id}
      value={value}
      onChange={(event) => onChange(event.target.value)}
      disabled={disabled}
      className={control}
    >
      <option value="">Top of the organization</option>
      {nodes.map((node) => (
        <option key={node.group.id} value={node.group.id}>
          {[...node.ancestors, node.group.name].join(" / ")}
        </option>
      ))}
    </Select>
  );
}

/** Creates a group, at the top or under `parent`. */
export function NewGroupDialog({
  organization,
  groups,
  parent,
  open,
  onOpenChange,
  onCreated,
}: {
  organization: { id: string; name: string };
  groups: readonly GroupResponse[];
  parent: string | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (group: GroupResponse) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <NewGroup
          organization={organization}
          groups={groups}
          parent={parent}
          onDone={(group) => {
            onOpenChange(false);
            onCreated(group);
          }}
        />
      </DialogContent>
    </Dialog>
  );
}

function NewGroup({
  organization,
  groups,
  parent: initialParent,
  onDone,
}: {
  organization: { id: string; name: string };
  groups: readonly GroupResponse[];
  parent: string | null;
  onDone: (group: GroupResponse) => void;
}) {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [parent, setParent] = useState(initialParent ?? "");
  const [key] = useState(() => newIdempotencyKey(CATALOG_CREATE.id));
  const problem = name ? nameProblem(name) : null;
  const create = useMutation({
    mutationFn: () =>
      api.post<GroupResponse>(
        "/v1/groups",
        { organization_id: organization.id, parent_group_id: parent || null, name: name.trim() },
        key,
      ),
    onSuccess: (group) => {
      toast.success(`Group ${group.name} created`);
      void queryClient.invalidateQueries({ queryKey: scopes.groups });
      onDone(group);
    },
  });
  const frozen = create.isPending || create.isError;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (name.trim() && !problem && !frozen) create.mutate();
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogTitle>New group in {organization.name}</DialogTitle>
      <DialogDescription>Names are unique among the groups that share a parent.</DialogDescription>
      <label className={field}>
        <span className="font-medium">Name</span>
        <Input
          value={name}
          onChange={(event) => setName(event.target.value)}
          readOnly={frozen}
          autoFocus
          aria-invalid={problem !== null}
          className={control}
        />
      </label>
      <div className={field}>
        <label htmlFor="new-group-parent" className="font-medium">
          Inside
        </label>
        <ParentSelect
          id="new-group-parent"
          nodes={groupTree(groups)}
          value={parent}
          onChange={setParent}
          disabled={frozen}
        />
      </div>
      <CommandLine>
        {createGroupCommand(organization.id, name.trim() || "<name>", parent || null)}
      </CommandLine>
      <OperationError call={create} problem={problem} />
      <OperationFooter
        call={create}
        onConfirm={() => create.mutate()}
        label="Create group"
        retryLabel="Retry create"
        variant="primary"
        disabled={!name.trim() || problem !== null}
        plain
      />
    </form>
  );
}

/** Gives a group a new name. */
export function RenameGroupDialog({
  group,
  open,
  onOpenChange,
}: {
  group: GroupResponse;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <RenameGroup group={group} onDone={() => onOpenChange(false)} />
      </DialogContent>
    </Dialog>
  );
}

function RenameGroup({ group, onDone }: { group: GroupResponse; onDone: () => void }) {
  const queryClient = useQueryClient();
  const [name, setName] = useState(group.name);
  const [key] = useState(() => newIdempotencyKey(CATALOG_RENAME.id));
  const problem = nameProblem(name);
  const changed = name.trim() !== group.name;
  const rename = useMutation({
    mutationFn: () =>
      api.patch<GroupResponse>(`/v1/groups/${group.id}`, { name: name.trim() }, key),
    onSuccess: (renamed) => {
      toast.success(`${group.name} is now ${renamed.name}`);
      void queryClient.invalidateQueries({ queryKey: scopes.groups });
      onDone();
    },
  });
  const frozen = rename.isPending || rename.isError;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (changed && !problem && !frozen) rename.mutate();
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogTitle>Rename {group.name}</DialogTitle>
      <DialogDescription>
        Its members, nested groups, and history stay as they are.
      </DialogDescription>
      <label className={field}>
        <span className="font-medium">Name</span>
        <Input
          value={name}
          onChange={(event) => setName(event.target.value)}
          readOnly={frozen}
          autoFocus
          aria-invalid={problem !== null}
          className={control}
        />
      </label>
      <CommandLine>{renameGroupCommand(group.id, name.trim())}</CommandLine>
      <OperationError call={rename} problem={changed ? problem : null} />
      <OperationFooter
        call={rename}
        onConfirm={() => rename.mutate()}
        label="Rename"
        retryLabel="Retry rename"
        variant="primary"
        disabled={!changed || problem !== null}
        plain
      />
    </form>
  );
}

/** Puts a group under another of its organization, or at the top. */
export function MoveGroupDialog({
  group,
  groups,
  open,
  onOpenChange,
}: {
  group: GroupResponse;
  groups: readonly GroupResponse[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={open} onOpenChange={onOpenChange}>
      {(done) => <MoveGroup group={group} groups={groups} onDone={done} />}
    </OperationDialog>
  );
}

function MoveGroup({
  group,
  groups,
  onDone,
}: {
  group: GroupResponse;
  groups: readonly GroupResponse[];
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [parent, setParent] = useState(group.parent_group_id ?? "");
  const [key] = useState(() => newIdempotencyKey(CATALOG_MOVE.id));
  const targets = moveTargets(groups, group.id);
  const move = useMutation({
    mutationFn: () =>
      api.post<GroupResponse>(
        `/v1/groups/${group.id}/move`,
        { parent_group_id: parent || null },
        key,
      ),
    onSuccess: () => {
      const where = groups.find((candidate) => candidate.id === parent)?.name;
      toast.success(where ? `${group.name} moved into ${where}` : `${group.name} moved to the top`);
      void queryClient.invalidateQueries({ queryKey: scopes.groups });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Move {group.name}</AlertDialogTitle>
      <AlertDialogDescription>
        Its nested groups and members move with it. A group cannot go inside itself.
      </AlertDialogDescription>
      <div className={field}>
        <label htmlFor="move-group-parent" className="font-medium">
          Into
        </label>
        <ParentSelect
          id="move-group-parent"
          nodes={targets}
          value={parent}
          onChange={setParent}
          disabled={move.isPending || move.isError}
        />
      </div>
      <CommandLine>{moveGroupCommand(group.id, parent || null)}</CommandLine>
      <OperationError call={move} />
      <OperationFooter
        call={move}
        onConfirm={() => move.mutate()}
        label="Move group"
        retryLabel="Retry move"
        variant="primary"
        disabled={parent === (group.parent_group_id ?? "")}
      />
    </>
  );
}

/** Deletes a group; with nested groups or members, `force` removes them too. */
export function DeleteGroupDialog({
  group,
  nested,
  members,
  open,
  onOpenChange,
  onDeleted,
}: {
  group: GroupResponse;
  /** Groups under it, at any depth. */
  nested: number;
  /** Direct members of it and of the groups under it, or null while loading. */
  members: number | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDeleted: () => void;
}) {
  return (
    <OperationDialog open={open} onOpenChange={onOpenChange} destructive>
      {(done) => (
        <DeleteGroup
          group={group}
          nested={nested}
          members={members}
          onDone={() => {
            done();
            onDeleted();
          }}
        />
      )}
    </OperationDialog>
  );
}

function DeleteGroup({
  group,
  nested,
  members,
  onDone,
}: {
  group: GroupResponse;
  nested: number;
  members: number | null;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(CATALOG_DELETE.id));
  const force = nested > 0 || (members ?? 0) > 0;
  const remove = useMutation({
    mutationFn: () =>
      api.delete<DeleteResourceResponse>(`/v1/groups/${group.id}`, key, {
        force: force ? true : undefined,
      }),
    onSuccess: () => {
      toast.success(`Group ${group.name} deleted`);
      void queryClient.invalidateQueries({ queryKey: scopes.groups });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Delete {group.name} for good?</AlertDialogTitle>
      <AlertDialogDescription>
        This cannot be undone. Accounts stay: only memberships go.
      </AlertDialogDescription>
      <ul className="m-0 flex list-none flex-col gap-1.5 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs">
        {members === null ? (
          <li className="text-muted-foreground">Reading its members…</li>
        ) : !force ? (
          <li className="text-muted-foreground">Nothing but the group itself.</li>
        ) : (
          <>
            {nested > 0 && (
              <li className="grid grid-cols-[16px_1fr_auto] items-center gap-2">
                <span className="text-destructive" aria-hidden>
                  −
                </span>
                <span>Nested groups</span>
                <span className="font-mono text-muted-foreground">{nested}</span>
              </li>
            )}
            {members > 0 && (
              <li className="grid grid-cols-[16px_1fr_auto] items-center gap-2">
                <span className="text-destructive" aria-hidden>
                  −
                </span>
                <span>Memberships</span>
                <span className="font-mono text-muted-foreground">{members}</span>
              </li>
            )}
          </>
        )}
      </ul>
      <TypedConfirmation expected={group.name} value={typed} onChange={setTyped} />
      <CommandLine>{deleteGroupCommand(group.id, force)}</CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Delete group"
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={members === null || typed !== group.name}
      />
    </>
  );
}
