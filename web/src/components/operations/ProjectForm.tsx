/**
 * A project and its repositories in one form: with no project, it creates one
 * in the organization, then registers the repositories picked; with one, it
 * registers more. The setup wizard's project step makes the same requests;
 * this is the form the organization's home and Project settings open in a
 * side panel, so neither sends the operator to another screen.
 *
 * Every request is keyed by what it creates (`useIntentKeys`), and the
 * project is kept as soon as it exists, so a retry after a failed
 * registration reuses it rather than creating a second.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { scopes, useConnections, useDiscoveredRepositories, useRepositories } from "@/api/queries";
import { ConnectGithubForm } from "@/components/operations/ConnectGithub";
import { CommandLine } from "@/components/operations/OperationDialog";
import {
  DEFAULT_POLICY,
  isRegistered,
  type MergePolicy,
  MergePolicyFields,
  RepositoryPicker,
  registerRepositories,
} from "@/components/operations/RepositoryPicker";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { nameProblem, type OAuthReturn, setupCommand } from "@/domain/setup";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import { CATALOG_CREATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useIntentKeys } from "@/hooks/use-intent-keys";

/** The active GitHub connections a project of `organizationId` can use:
 * the organization's, and the project's own once it exists. Oldest first. */
export function usableConnections(
  connections: readonly ConnectionResponse[],
  organizationId: string,
  projectId: string | null,
): ConnectionResponse[] {
  return connections.filter(
    ({ owner, provider, status }) =>
      provider === "github" &&
      status === "active" &&
      ((owner.owner_type === "organization" && owner.owner_id === organizationId) ||
        (owner.owner_type === "project" && owner.owner_id === projectId)),
  );
}

export function ProjectForm({
  organization,
  project,
  returnTo,
  onLeave,
  onDone,
}: {
  organization: { id: string; name: string };
  /** The project to add repositories to; null to create one. */
  project: ProjectResponse | null;
  /** Where GitHub sends the browser back when a connection is made here. */
  returnTo: OAuthReturn;
  /** Runs just before the browser leaves for GitHub. */
  onLeave?: () => void;
  onDone: (project: ProjectResponse) => void;
}) {
  const queryClient = useQueryClient();
  const keyFor = useIntentKeys();
  const [name, setName] = useState("");
  const [created, setCreated] = useState<ProjectResponse | null>(null);
  const owned = project ?? created;
  const connections = useConnections(true);
  const usable = usableConnections(
    connections.data?.connections ?? [],
    organization.id,
    owned?.id ?? null,
  );
  const [connectionId, setConnectionId] = useState<string | null>(null);
  // The newest one unless the operator picked another.
  const connection = usable.find(({ id }) => id === connectionId) ?? usable.at(-1) ?? null;
  const registered = useRepositories(owned?.id ?? null).data?.repositories ?? [];
  const found = useDiscoveredRepositories(connection?.id ?? "", connection !== null);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [policy, setPolicy] = useState<MergePolicy>(DEFAULT_POLICY);

  const items = found.data?.pages.flatMap((page) => page.items) ?? [];
  const chosen = items.filter((item) => picked.has(item.target) && !isRegistered(item, registered));
  const trimmed = name.trim();
  const problem = owned ? null : nameProblem(name, "project");

  const save = useMutation({
    mutationFn: async () => {
      let target = owned;
      if (!target) {
        target = await api.post<ProjectResponse>(
          "/v1/projects",
          { name: trimmed, owner: { owner_type: "organization", owner_id: organization.id } },
          keyFor(CATALOG_CREATE.id, `project:${organization.id}:${trimmed}`),
        );
        // Kept before the repositories, so a retry reuses the project.
        setCreated(target);
        void queryClient.invalidateQueries({ queryKey: scopes.projects });
      }
      await registerRepositories({
        projectId: target.id,
        items: chosen,
        connection,
        policy,
        keyFor,
      });
      return target;
    },
    onSuccess: (target) => {
      if (chosen.length > 0) {
        void queryClient.invalidateQueries({ queryKey: scopes.repositories });
      }
      toast.success(
        chosen.length === 0
          ? `Project ${target.name} created`
          : `${chosen.length} repositor${chosen.length === 1 ? "y" : "ies"} registered in ${target.name}`,
      );
      onDone(target);
    },
  });

  const label = save.isPending
    ? "Saving…"
    : save.isError
      ? "Retry"
      : owned
        ? chosen.length === 0
          ? "Register repositories"
          : `Register ${chosen.length} repositor${chosen.length === 1 ? "y" : "ies"}`
        : chosen.length > 0
          ? `Create project and register ${chosen.length}`
          : "Create project";

  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(event) => {
        event.preventDefault();
        if (problem === null && !save.isPending) save.mutate();
      }}
    >
      {owned ? (
        <p className="m-0 text-[13px] text-soft">
          In <strong className="text-foreground">{owned.name}</strong>, owned by {organization.name}
          .
        </p>
      ) : (
        <div className="flex flex-col gap-1.5">
          <label htmlFor="project-form-name" className="text-xs font-medium text-soft">
            Project name
          </label>
          <Input
            id="project-form-name"
            value={name}
            onChange={(event) => {
              setName(event.target.value);
              save.reset();
            }}
            readOnly={save.isPending}
            autoFocus
            autoComplete="off"
            aria-invalid={trimmed && problem ? true : undefined}
            className="h-9 bg-surface text-[13px]"
          />
          {trimmed && problem ? (
            <span className="text-xs text-destructive">{problem}</span>
          ) : (
            <span className="text-xs leading-[18px] text-faint">
              A project groups repositories, their tasks, and the agents that work on them.
            </span>
          )}
        </div>
      )}

      <div className="flex flex-col gap-1.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-medium text-soft">Repositories</span>
          {usable.length > 1 && connection && (
            <>
              <label htmlFor="project-form-connection" className="sr-only">
                Connection
              </label>
              <Select
                id="project-form-connection"
                value={connection.id}
                disabled={save.isPending}
                onChange={(event) => {
                  setConnectionId(event.target.value);
                  setPicked(new Set());
                }}
                className="h-8 w-48"
              >
                {usable.map((candidate) => (
                  <option key={candidate.id} value={candidate.id}>
                    {candidate.name}
                  </option>
                ))}
              </Select>
            </>
          )}
        </div>
        {connections.isPending ? (
          <Empty>Looking for a connection…</Empty>
        ) : connection ? (
          <RepositoryPicker
            id="project-form-filter"
            connection={connection}
            registered={registered}
            picked={picked}
            onPicked={setPicked}
            disabled={save.isPending}
          />
        ) : (
          <div className="flex flex-col gap-2 rounded-lg border border-dashed border-border-strong p-3.5">
            <p className="m-0 text-[13px] leading-5 text-soft">
              {organization.name} has no GitHub connection yet. Connect one to pick repositories
              {owned ? "" : ", or create the project now and add them later"}.
            </p>
            <ConnectGithubForm
              id="project-form-connect"
              organizationId={organization.id}
              returnTo={returnTo}
              onLeave={onLeave}
            />
          </div>
        )}
      </div>

      {connection && <MergePolicyFields policy={policy} onPolicy={setPolicy} />}

      {!owned && (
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
      )}
      {save.error ? (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(save.error)}
        </p>
      ) : null}
      <div className="flex justify-end">
        <Button
          type="submit"
          size="lg"
          variant="primary"
          disabled={problem !== null || save.isPending || (owned !== null && chosen.length === 0)}
        >
          {label}
        </Button>
      </div>
    </form>
  );
}
