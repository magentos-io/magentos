/**
 * Creates a project in an organization: the request the setup wizard makes at
 * its third step, for when the organization already exists. The dialog makes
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
  OperationError,
  OperationFooter,
} from "@/components/operations/OperationDialog";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { nameProblem, setupCommand } from "@/domain/setup";
import { CATALOG_CREATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";

export function NewProjectDialog({
  organization,
  open,
  onOpenChange,
  onCreated,
}: {
  organization: { id: string; name: string };
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (project: ProjectResponse) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <NewProject
          organization={organization}
          onDone={(project) => {
            onOpenChange(false);
            onCreated(project);
          }}
        />
      </DialogContent>
    </Dialog>
  );
}

function NewProject({
  organization,
  onDone,
}: {
  organization: { id: string; name: string };
  onDone: (project: ProjectResponse) => void;
}) {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [key] = useState(() => newIdempotencyKey(CATALOG_CREATE.id));
  const trimmed = name.trim();
  const problem = trimmed ? nameProblem(name, "project") : null;
  const create = useMutation({
    mutationFn: () =>
      api.post<ProjectResponse>(
        "/v1/projects",
        { name: trimmed, owner: { owner_type: "organization", owner_id: organization.id } },
        key,
      ),
    onSuccess: (project) => {
      toast.success(`Project ${project.name} created`);
      void queryClient.invalidateQueries({ queryKey: scopes.projects });
      onDone(project);
    },
  });
  const frozen = create.isPending || create.isError;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (trimmed && !problem && !frozen) create.mutate();
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogTitle>New project in {organization.name}</DialogTitle>
      <DialogDescription>
        A project groups repositories, their tasks, and the agents that work on them.
      </DialogDescription>
      <label className="flex flex-col gap-1.5 text-xs text-soft">
        <span className="font-medium">Name</span>
        <Input
          value={name}
          onChange={(event) => setName(event.target.value)}
          readOnly={frozen}
          autoFocus
          autoComplete="off"
          aria-invalid={problem !== null}
          className="h-[34px] bg-panel text-[13px]"
        />
      </label>
      <CommandLine>
        {setupCommand(2, {
          organizationName: organization.name,
          organizationId: organization.id,
          connectionName: "",
          projectName: name,
          projectId: null,
          agentName: "",
          ttl: "",
        })}
      </CommandLine>
      <OperationError call={create} problem={problem} />
      <OperationFooter
        call={create}
        onConfirm={() => create.mutate()}
        label="Create project"
        retryLabel="Retry create"
        variant="primary"
        disabled={!trimmed || problem !== null}
        plain
      />
    </form>
  );
}
