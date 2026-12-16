/** The writes on role bindings: give a role, and take it back. */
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
import { Select } from "@/components/ui/input";
import { giveRoleCommand, takeBackRoleCommand } from "@/domain/commands";
import { groupTree } from "@/domain/members";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { CreateRoleBindingRequest } from "@/gen/CreateRoleBindingRequest";
import type { GroupResponse } from "@/gen/GroupResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import { ROLE_GIVE, ROLE_TAKE_BACK } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { RoleBindingResponse } from "@/gen/RoleBindingResponse";
import type { RoleResponse } from "@/gen/RoleResponse";
import type { UserResponse } from "@/gen/UserResponse";

const field = "flex flex-col gap-1.5 text-xs text-soft";
const control = "h-[34px] bg-panel text-[13px]";

type HolderKind = "user" | "group";
type ScopeKind = "organization" | "project" | "agent";

/** What the form may choose from. */
export type Choices = {
  roles: readonly RoleResponse[];
  users: readonly UserResponse[];
  groups: readonly GroupResponse[];
  organizations: readonly OrganizationResponse[];
  projects: readonly ProjectResponse[];
  /** Agents someone registered: only those can be given a role on. */
  agents: readonly AgentResponse[];
};

/** Gives a person or a group a role on an organization, a project, or an
 * agent. `holder` presets who gets it. */
export function GiveRoleDialog({
  open,
  onOpenChange,
  choices,
  holder,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  choices: Choices;
  holder?: { kind: HolderKind; id: string };
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        {open && <GiveRole choices={choices} holder={holder} onDone={() => onOpenChange(false)} />}
      </DialogContent>
    </Dialog>
  );
}

function GiveRole({
  choices,
  holder: preset,
  onDone,
}: {
  choices: Choices;
  holder?: { kind: HolderKind; id: string };
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const agents = choices.agents.filter((agent) => agent.owner_id !== null);
  const [holderKind, setHolderKind] = useState<HolderKind>(preset?.kind ?? "user");
  const [holderId, setHolderId] = useState(preset?.id ?? "");
  const [role, setRole] = useState(
    String(choices.roles.find((r) => r.name === "member")?.role ?? ""),
  );
  const [scopeKind, setScopeKind] = useState<ScopeKind>(
    choices.organizations.length > 0 ? "organization" : "project",
  );
  const [scopeId, setScopeId] = useState("");
  const [key] = useState(() => newIdempotencyKey(ROLE_GIVE.id));
  const scopeChoices: { id: string; name: string }[] =
    scopeKind === "organization"
      ? [...choices.organizations]
      : scopeKind === "project"
        ? [...choices.projects]
        : agents;
  const ready = holderId !== "" && role !== "" && scopeId !== "";
  const give = useMutation({
    mutationFn: () => {
      const request: CreateRoleBindingRequest = {
        role: role as CreateRoleBindingRequest["role"],
        user_id: holderKind === "user" ? holderId : null,
        group_id: holderKind === "group" ? holderId : null,
        organization_id: scopeKind === "organization" ? scopeId : null,
        project_id: scopeKind === "project" ? scopeId : null,
        agent_id: scopeKind === "agent" ? scopeId : null,
      };
      return api.post<RoleBindingResponse>("/v1/role-bindings", request, key);
    },
    onSuccess: (binding) => {
      toast.success(`${binding.role_name} given`);
      void queryClient.invalidateQueries({ queryKey: scopes.roles });
      onDone();
    },
  });
  const frozen = give.isPending || give.isError;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (ready && !frozen) give.mutate();
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogTitle>Give a role</DialogTitle>
      <DialogDescription>
        You can give only what you hold on the same scope. A group's role reaches its members and
        those of its subgroups.
      </DialogDescription>
      <div className={field}>
        <label htmlFor="give-holder-kind" className="font-medium">
          To
        </label>
        <div className="grid grid-cols-[110px_1fr] gap-2">
          <Select
            id="give-holder-kind"
            value={holderKind}
            onChange={(event) => {
              setHolderKind(event.target.value as HolderKind);
              setHolderId("");
            }}
            disabled={frozen || preset !== undefined}
            className={control}
          >
            <option value="user">Person</option>
            <option value="group">Group</option>
          </Select>
          <Select
            aria-label="Who"
            value={holderId}
            onChange={(event) => setHolderId(event.target.value)}
            disabled={frozen || preset !== undefined}
            className={control}
          >
            <option value="">Choose…</option>
            {holderKind === "user"
              ? choices.users
                  .filter((user) => !user.disabled_at)
                  .map((user) => (
                    <option key={user.id} value={user.id}>
                      {user.name}
                    </option>
                  ))
              : groupTree(choices.groups).map((node) => (
                  <option key={node.group.id} value={node.group.id}>
                    {[...node.ancestors, node.group.name].join(" / ")}
                  </option>
                ))}
          </Select>
        </div>
      </div>
      <div className={field}>
        <label htmlFor="give-role" className="font-medium">
          Role
        </label>
        <Select
          id="give-role"
          value={role}
          onChange={(event) => setRole(event.target.value)}
          disabled={frozen}
          className={control}
        >
          {choices.roles.map((candidate) => (
            <option key={String(candidate.role)} value={String(candidate.role)}>
              {candidate.name}
              {candidate.predefined ? "" : " (custom)"}
            </option>
          ))}
        </Select>
      </div>
      <div className={field}>
        <label htmlFor="give-scope-kind" className="font-medium">
          On
        </label>
        <div className="grid grid-cols-[110px_1fr] gap-2">
          <Select
            id="give-scope-kind"
            value={scopeKind}
            onChange={(event) => {
              setScopeKind(event.target.value as ScopeKind);
              setScopeId("");
            }}
            disabled={frozen}
            className={control}
          >
            <option value="organization">Organization</option>
            <option value="project">Project</option>
            <option value="agent">Agent</option>
          </Select>
          <Select
            aria-label="Where"
            value={scopeId}
            onChange={(event) => setScopeId(event.target.value)}
            disabled={frozen}
            className={control}
          >
            <option value="">Choose…</option>
            {scopeChoices.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
              </option>
            ))}
          </Select>
        </div>
      </div>
      <CommandLine>
        {giveRoleCommand({
          role: role || "<role>",
          holder: { kind: holderKind, id: holderId || "<id>" },
          scope: { kind: scopeKind, id: scopeId || "<id>" },
        })}
      </CommandLine>
      <OperationError call={give} />
      <OperationFooter
        call={give}
        onConfirm={() => give.mutate()}
        label="Give role"
        retryLabel="Retry give"
        variant="primary"
        disabled={!ready}
        plain
      />
    </form>
  );
}

/** Takes a role back. `holder` and `scope` are the names the dialog shows. */
export function TakeBackDialog({
  target,
  onOpenChange,
}: {
  target: { binding: RoleBindingResponse; holder: string; scope: string } | null;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <OperationDialog open={target !== null} onOpenChange={onOpenChange}>
      {(done) => target && <TakeBack {...target} onDone={done} />}
    </OperationDialog>
  );
}

function TakeBack({
  binding,
  holder,
  scope,
  onDone,
}: {
  binding: RoleBindingResponse;
  holder: string;
  scope: string;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [key] = useState(() => newIdempotencyKey(ROLE_TAKE_BACK.id));
  const takeBack = useMutation({
    mutationFn: () => api.delete<RoleBindingResponse>(`/v1/role-bindings/${binding.id}`, key),
    onSuccess: () => {
      toast.success(`${binding.role_name} taken back from ${holder}`);
      void queryClient.invalidateQueries({ queryKey: scopes.roles });
      onDone();
    },
  });
  return (
    <>
      <AlertDialogTitle>
        Take {binding.role_name} back from {holder}?
      </AlertDialogTitle>
      <AlertDialogDescription>
        {holder} no longer holds it on {scope}, from their next request. What other roles allow
        stays.
      </AlertDialogDescription>
      <CommandLine>{takeBackRoleCommand(binding.id)}</CommandLine>
      <OperationError call={takeBack} />
      <OperationFooter
        call={takeBack}
        onConfirm={() => takeBack.mutate()}
        label="Take back"
        retryLabel="Retry take back"
        variant="danger-solid"
      />
    </>
  );
}
