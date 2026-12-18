/**
 * A project's repositories and how the worker integrates each one: approvals,
 * merge method, and the connection it reaches its Git host through. Each
 * choice is a `confirm` operation, so picking a value asks before sending.
 */
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { scopes, useConnections, useEnvironments, useRepositories } from "@/api/queries";
import { ConfirmUpdate, type FieldUpdate } from "@/components/operations/ConfirmUpdate";
import { ProjectForm } from "@/components/operations/ProjectForm";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { SidePanel } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { Select } from "@/components/ui/input";
import { APPROVAL_CHOICES, eligibleConnections, MERGE_METHODS } from "@/domain/project-settings";
import { ENVIRONMENT_PUT, REPOSITORY_UPDATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

/** One pending choice: the request it sends and how the dialog shows it. */
type Pending = {
  repository: RepositoryResponse;
  update: FieldUpdate;
  command: string;
  send: (key: string) => Promise<unknown>;
};

const DETACHED = "";

export function RepositoriesSection({ project }: { project: ProjectResponse }) {
  const { can, offers, organizations } = useWorkspace();
  const queryClient = useQueryClient();
  const repositories = useRepositories(project.id);
  const environments = useEnvironments("projects", project.id, offers(ENVIRONMENT_PUT));
  const environmentNames = environments.data?.environments.map(({ name }) => name) ?? [];
  const manages = can(CATALOG_MANAGE);
  const connections = useConnections(manages);
  const editable = offers(REPOSITORY_UPDATE);
  const [pending, setPending] = useState<Pending | null>(null);
  const [registering, setRegistering] = useState(false);
  // Repositories are picked from the owning organization's connections; a
  // project a user owns registers them from Connections.
  const owner =
    project.owner?.owner_type === "organization"
      ? (organizations.find(({ id }) => id === project.owner?.owner_id) ?? null)
      : null;

  const all = connections.data?.connections ?? [];
  const eligible = eligibleConnections(all, project);
  const connectionName = (id: string | null) =>
    id === null ? "none" : (all.find((connection) => connection.id === id)?.name ?? id.slice(0, 8));

  const patch = (repository: RepositoryResponse, body: Record<string, unknown>) => (key: string) =>
    api.patch<RepositoryResponse>(`/v1/repositories/${repository.id}`, body, key);

  const choose = {
    approvals: (repository: RepositoryResponse, value: number) =>
      setPending({
        repository,
        update: {
          label: "Approvals",
          from: String(repository.required_approvals),
          to: String(value),
        },
        command: `magentos repositories update --repository-id ${repository.id} --required-approvals ${value}`,
        send: patch(repository, { required_approvals: value }),
      }),
    merge: (repository: RepositoryResponse, value: string) =>
      setPending({
        repository,
        update: { label: "Merge method", from: repository.merge_method, to: value },
        command: `magentos repositories update --repository-id ${repository.id} --merge-method ${value}`,
        send: patch(repository, { merge_method: value }),
      }),
    environment: (repository: RepositoryResponse, value: string) =>
      setPending({
        repository,
        update: {
          label: "Agent environment",
          from: repository.agent_environment ?? "none",
          to: value || "none",
        },
        command: `magentos repositories update --repository-id ${repository.id} --agent-environment "${value}"`,
        send: patch(repository, { agent_environment: value }),
      }),
    connection: (repository: RepositoryResponse, value: string) => {
      const connectionId = value === DETACHED ? null : value;
      setPending({
        repository,
        update: {
          label: "Connection",
          from: connectionName(repository.connection_id),
          to: connectionName(connectionId),
        },
        command:
          connectionId === null
            ? `magentos repositories set-connection --repository-id ${repository.id} --detach`
            : `magentos repositories set-connection --repository-id ${repository.id} --connection-id ${connectionId}`,
        send: (key) =>
          api.put<RepositoryResponse>(
            `/v1/repositories/${repository.id}/connection`,
            { connection_id: connectionId },
            key,
          ),
      });
    },
  };

  const list = repositories.data?.repositories ?? [];
  return (
    <Section
      id="repositories"
      title="Repositories"
      description="The worker merges a change once it has the approvals its repository asks for, with the repository's merge method. A new policy applies to the next decision, changes already open included."
      action={
        manages &&
        (owner ? (
          <Button size="lg" onClick={() => setRegistering(true)}>
            Register repositories
          </Button>
        ) : (
          <Button asChild size="lg">
            <Link to="/connections">Register repository</Link>
          </Button>
        ))
      }
    >
      <Card>
        {repositories.isPending ? (
          <Empty>Loading repositories…</Empty>
        ) : repositories.isError ? (
          <Empty>
            <span role="alert">{describeError(repositories.error)}</span>
          </Empty>
        ) : list.length === 0 ? (
          <Empty>No repository yet. Register one from a connection.</Empty>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[720px] border-collapse text-xs">
              <thead>
                <tr className="text-left text-[11px] font-semibold text-faint">
                  <th className="border-b border-row px-3.5 py-2 font-semibold">REPOSITORY</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">CONNECTION</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">APPROVALS</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">MERGE</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">
                    AGENT ENVIRONMENT
                  </th>
                </tr>
              </thead>
              <tbody>
                {list.map((repository) => (
                  <tr key={repository.id}>
                    <td className="border-b border-row px-3.5 py-2.5">
                      <div className="font-mono font-medium text-foreground">{repository.name}</div>
                      <div className="mt-0.5 font-mono text-[11px] text-faint">
                        {repository.default_ref} · {repository.git_remote_url}
                      </div>
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      {editable && manages ? (
                        <Select
                          aria-label={`Connection of ${repository.name}`}
                          value={repository.connection_id ?? DETACHED}
                          onChange={(event) => choose.connection(repository, event.target.value)}
                          className="max-w-[200px]"
                        >
                          <option value={DETACHED}>None (public)</option>
                          {eligible.map((connection) => (
                            <option key={connection.id} value={connection.id}>
                              {connection.name}
                            </option>
                          ))}
                          {repository.connection_id !== null &&
                            !eligible.some((c) => c.id === repository.connection_id) && (
                              <option value={repository.connection_id}>
                                {connectionName(repository.connection_id)}
                              </option>
                            )}
                        </Select>
                      ) : (
                        <span className="font-mono text-soft">
                          {connectionName(repository.connection_id)}
                        </span>
                      )}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      {editable ? (
                        <Select
                          aria-label={`Approvals for ${repository.name}`}
                          value={repository.required_approvals}
                          onChange={(event) =>
                            choose.approvals(repository, Number(event.target.value))
                          }
                        >
                          {APPROVAL_CHOICES.map((n) => (
                            <option key={n} value={n}>
                              {n}
                            </option>
                          ))}
                        </Select>
                      ) : (
                        repository.required_approvals
                      )}
                      {repository.required_approvals === 0 && (
                        <div className="mt-1 text-[11px] text-status-validating">
                          merges once checks pass
                        </div>
                      )}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      {editable ? (
                        <Select
                          aria-label={`Merge method for ${repository.name}`}
                          value={repository.merge_method}
                          onChange={(event) => choose.merge(repository, event.target.value)}
                        >
                          {MERGE_METHODS.map((method) => (
                            <option key={method} value={method}>
                              {method}
                            </option>
                          ))}
                        </Select>
                      ) : (
                        <span className="font-mono">{repository.merge_method}</span>
                      )}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      {editable ? (
                        <Select
                          aria-label={`Agent environment for ${repository.name}`}
                          value={repository.agent_environment ?? ""}
                          onChange={(event) => choose.environment(repository, event.target.value)}
                        >
                          <option value="">none (base layers only)</option>
                          {[
                            ...new Set([
                              ...environmentNames,
                              ...(repository.agent_environment
                                ? [repository.agent_environment]
                                : []),
                            ]),
                          ].map((name) => (
                            <option key={name} value={name}>
                              {name}
                            </option>
                          ))}
                        </Select>
                      ) : (
                        <span className="font-mono">{repository.agent_environment ?? "none"}</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
      <ConfirmUpdate
        spec={REPOSITORY_UPDATE}
        title={`Change ${pending?.repository.name ?? "the repository"}?`}
        description={
          pending?.update.label === "Approvals" && pending.update.to === "0"
            ? "With no approval, a change merges as soon as its checks pass: nothing a person read stands between an agent and the target branch."
            : undefined
        }
        updates={pending ? [pending.update] : null}
        command={pending?.command ?? ""}
        confirmLabel="Apply"
        send={(key) => pending?.send(key) ?? Promise.resolve()}
        onSent={() => {
          toast.success(`${pending?.repository.name} updated`);
          setPending(null);
          void queryClient.invalidateQueries({ queryKey: scopes.repositories });
        }}
        onCancel={() => setPending(null)}
      />
      {owner && (
        <SidePanel
          open={registering}
          onOpenChange={setRegistering}
          title={`Register repositories in ${project.name}`}
        >
          <ProjectForm
            organization={owner}
            project={project}
            returnTo="/project"
            onDone={() => setRegistering(false)}
          />
        </SidePanel>
      )}
    </Section>
  );
}
