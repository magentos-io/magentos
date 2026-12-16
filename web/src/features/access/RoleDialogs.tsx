/**
 * The writes on custom roles: define, edit, and delete. Each dialog makes one
 * idempotency key when it opens and reuses it on every retry.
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
} from "@/components/operations/OperationDialog";
import {
  AlertDialogDescription,
  AlertDialogTitle,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { permissionLabel, roleNameProblem } from "@/domain/access";
import { defineRoleCommand, deleteRoleCommand, editRoleCommand } from "@/domain/commands";
import { ROLE_DEFINE, ROLE_DELETE, ROLE_EDIT } from "@/gen/ops";
import { USER_PERMISSIONS } from "@/gen/permissions";
import type { RoleResponse } from "@/gen/RoleResponse";

const field = "flex flex-col gap-1.5 text-xs text-soft";
const control = "h-[34px] bg-panel text-[13px]";

/** Defines a custom role, or changes `role` when one is given. */
export function RoleDialog({
  open,
  onOpenChange,
  role,
  roles,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  role: RoleResponse | null;
  roles: readonly RoleResponse[];
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        {open && <RoleForm role={role} roles={roles} onDone={() => onOpenChange(false)} />}
      </DialogContent>
    </Dialog>
  );
}

function RoleForm({
  role,
  roles,
  onDone,
}: {
  role: RoleResponse | null;
  roles: readonly RoleResponse[];
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [name, setName] = useState(role?.name ?? "");
  const [description, setDescription] = useState(role?.description ?? "");
  const [chosen, setChosen] = useState(() => new Set(role?.permissions ?? []));
  const [key] = useState(() => newIdempotencyKey((role ? ROLE_EDIT : ROLE_DEFINE).id));
  const permissions = USER_PERMISSIONS.filter((permission) => chosen.has(permission));
  const problem = name ? roleNameProblem(name, roles, role ? String(role.role) : undefined) : null;
  const save = useMutation({
    mutationFn: () =>
      role
        ? api.patch<RoleResponse>(`/v1/roles/${role.role}`, { name, description, permissions }, key)
        : api.post<RoleResponse>("/v1/roles", { name, description, permissions }, key),
    onSuccess: (saved) => {
      toast.success(role ? `Role ${saved.name} changed` : `Role ${saved.name} defined`);
      void queryClient.invalidateQueries({ queryKey: scopes.roles });
      onDone();
    },
  });
  const frozen = save.isPending || save.isError;
  const ready = name !== "" && problem === null && permissions.length > 0;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (ready && !frozen) save.mutate();
  };
  const toggle = (permission: string) =>
    setChosen((current) => {
      const next = new Set(current);
      if (!next.delete(permission)) next.add(permission);
      return next;
    });

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogTitle>{role ? `Edit ${role.name}` : "Define a role"}</DialogTitle>
      <DialogDescription>
        {role
          ? "New permissions apply to everyone who holds the role, at their next request."
          : "A custom role is for the whole deployment: give it afterwards, on an organization, a project, or an agent."}
      </DialogDescription>
      <label className={field}>
        <span className="font-medium">Name</span>
        <Input
          value={name}
          onChange={(event) => setName(event.target.value)}
          readOnly={frozen}
          autoFocus
          autoComplete="off"
          spellCheck={false}
          aria-invalid={problem !== null}
          className={`${control} font-mono`}
        />
      </label>
      <label className={field}>
        <span className="font-medium">What it is for</span>
        <Input
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          readOnly={frozen}
          className={control}
        />
      </label>
      <fieldset className="m-0 flex min-w-0 flex-col gap-1 border-0 p-0" disabled={frozen}>
        <legend className="mb-1 p-0 text-xs font-medium text-soft">Permissions</legend>
        <div className="grid max-h-56 grid-cols-1 gap-x-4 gap-y-0.5 overflow-y-auto sm:grid-cols-2">
          {USER_PERMISSIONS.map((permission) => (
            <label
              key={permission}
              className="flex min-h-8 cursor-pointer items-center gap-2 text-[13px] text-soft"
            >
              <input
                type="checkbox"
                checked={chosen.has(permission)}
                onChange={() => toggle(permission)}
                className="size-4 accent-[var(--primary)]"
              />
              {permissionLabel(permission)}
            </label>
          ))}
        </div>
      </fieldset>
      <CommandLine>
        {role
          ? editRoleCommand(String(role.role), { name, description, permissions })
          : defineRoleCommand(name || "<name>", description, permissions)}
      </CommandLine>
      <OperationError
        call={save}
        problem={problem ?? (name && permissions.length === 0 ? "Choose a permission." : null)}
      />
      <OperationFooter
        call={save}
        onConfirm={() => save.mutate()}
        label={role ? "Save role" : "Define role"}
        retryLabel="Retry save"
        variant="primary"
        disabled={!ready}
        plain
      />
    </form>
  );
}

/** Deletes a custom role no binding gives. */
export function DeleteRoleDialog({
  role,
  given,
  onOpenChange,
}: {
  role: RoleResponse | null;
  /** How many bindings give it: it cannot be deleted while any does. */
  given: number;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={role !== null} onOpenChange={onOpenChange} destructive>
      {(done) => role && <DeleteRole role={role} given={given} onDone={done} />}
    </OperationDialog>
  );
}

function DeleteRole({
  role,
  given,
  onDone,
}: {
  role: RoleResponse;
  given: number;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [key] = useState(() => newIdempotencyKey(ROLE_DELETE.id));
  const remove = useMutation({
    mutationFn: () => api.delete<RoleResponse>(`/v1/roles/${role.role}`, key),
    onSuccess: () => {
      toast.success(`Role ${role.name} deleted`);
      void queryClient.invalidateQueries({ queryKey: scopes.roles });
      onDone();
    },
  });
  return (
    <>
      <AlertDialogTitle>Delete the role {role.name}?</AlertDialogTitle>
      <AlertDialogDescription>
        {given > 0
          ? `${given} binding${given === 1 ? " still gives" : "s still give"} it: take ${given === 1 ? "it" : "them"} back first.`
          : "No one holds it. Nothing changes for anyone."}
      </AlertDialogDescription>
      <CommandLine>{deleteRoleCommand(String(role.role))}</CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Delete role"
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={given > 0}
      />
    </>
  );
}
