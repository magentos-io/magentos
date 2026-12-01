/** A project's name and lease cap: `PATCH /v1/projects/{id}`. */
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { scopes } from "@/api/queries";
import { ConfirmUpdate, type FieldUpdate } from "@/components/operations/ConfirmUpdate";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { LEASE_SECONDS, leaseSecondsProblem, nameProblem } from "@/domain/project-settings";
import { PROJECT_UPDATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useWorkspace } from "@/workspace/context";

export function GeneralSection({ project }: { project: ProjectResponse }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const editable = offers(PROJECT_UPDATE);
  // The form starts from what the API holds; the key resets it when that moves.
  const [name, setName] = useState(project.name);
  const [lease, setLease] = useState(String(project.max_lease_seconds));
  const [pending, setPending] = useState<FieldUpdate[] | null>(null);

  const namePr = nameProblem(name);
  const leasePr = leaseSecondsProblem(lease);
  const body: { name?: string; max_lease_seconds?: number } = {};
  if (name.trim() !== project.name) body.name = name.trim();
  if (!leasePr && Number(lease) !== project.max_lease_seconds)
    body.max_lease_seconds = Number(lease);
  const changed = Object.keys(body).length > 0;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!changed || namePr || leasePr) return;
    setPending([
      ...(body.name !== undefined ? [{ label: "Name", from: project.name, to: body.name }] : []),
      ...(body.max_lease_seconds !== undefined
        ? [
            {
              label: "Lease cap",
              from: `${project.max_lease_seconds}s`,
              to: `${body.max_lease_seconds}s`,
            },
          ]
        : []),
    ]);
  };

  const command = [
    body.name !== undefined
      ? `magentos rename project ${project.id} ${JSON.stringify(body.name)}`
      : null,
    body.max_lease_seconds !== undefined
      ? `magentos projects update --project-id ${project.id} --max-lease-seconds ${body.max_lease_seconds}`
      : null,
  ]
    .filter(Boolean)
    .join(" && ");

  return (
    <Section
      id="general"
      title="General"
      description={<span className="font-mono">{project.mrn}</span>}
    >
      <Card>
        <form onSubmit={submit} className="grid gap-4 p-4 sm:grid-cols-2">
          <label className="flex flex-col gap-1.5 text-xs text-soft">
            <span className="font-medium">Name</span>
            <Input
              value={name}
              onChange={(event) => setName(event.target.value)}
              disabled={!editable}
              aria-invalid={namePr !== null}
              aria-describedby="project-name-help"
              className="h-9 text-[13px]"
            />
            <span id="project-name-help" className="text-faint">
              {namePr ?? "Unique within its owner; agents and the change log show it."}
            </span>
          </label>
          <label className="flex flex-col gap-1.5 text-xs text-soft">
            <span className="font-medium">Lease cap, in seconds</span>
            <Input
              type="number"
              inputMode="numeric"
              min={LEASE_SECONDS.min}
              max={LEASE_SECONDS.max}
              value={lease}
              onChange={(event) => setLease(event.target.value)}
              disabled={!editable}
              aria-invalid={leasePr !== null}
              aria-describedby="project-lease-help"
              className="h-9 text-[13px]"
            />
            <span id="project-lease-help" className="text-faint">
              {leasePr ??
                "The longest lease an agent of this project holds before it must renew. A lease already granted keeps its expiry."}
            </span>
          </label>
          {editable && (
            <div className="flex justify-end sm:col-span-2">
              <Button
                type="submit"
                size="lg"
                variant="primary"
                disabled={!changed || !!namePr || !!leasePr}
              >
                Save
              </Button>
            </div>
          )}
        </form>
      </Card>
      <ConfirmUpdate
        spec={PROJECT_UPDATE}
        title={`Update ${project.name}?`}
        updates={pending}
        command={command}
        confirmLabel="Update project"
        send={(key) => api.patch<ProjectResponse>(`/v1/projects/${project.id}`, body, key)}
        onSent={() => {
          setPending(null);
          toast.success(`${body.name ?? project.name} updated`);
          void queryClient.invalidateQueries({ queryKey: scopes.projects });
        }}
        onCancel={() => setPending(null)}
      />
    </Section>
  );
}
