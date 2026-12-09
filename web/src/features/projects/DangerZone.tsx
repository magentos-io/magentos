/**
 * Moving a project to another owner and deleting it. Both preview first: the
 * move asks the API what it would detach, the delete reads what it removes.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { scopes, useOrganizations, useTree } from "@/api/queries";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "@/components/operations/OperationDialog";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { Select } from "@/components/ui/input";
import { descendantCounts } from "@/domain/project-settings";
import type { DeleteResourceResponse } from "@/gen/DeleteResourceResponse";
import type { MoveReport } from "@/gen/MoveReport";
import { CATALOG_DELETE, CATALOG_MOVE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useWorkspace } from "@/workspace/context";

export function DangerZone({ project }: { project: ProjectResponse }) {
  const { offers } = useWorkspace();
  const organizations = useOrganizations(offers(CATALOG_MOVE));
  const [target, setTarget] = useState("");
  const [moving, setMoving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  if (!offers(CATALOG_MOVE) && !offers(CATALOG_DELETE)) return null;

  const others = (organizations.data?.organizations ?? []).filter(
    (organization) =>
      !(project.owner?.owner_type === "organization" && project.owner.owner_id === organization.id),
  );
  const targetName = others.find((organization) => organization.id === target)?.name ?? "";

  return (
    <Section
      id="danger"
      title="Danger zone"
      danger
      description="Each action shows what it changes before anything is written."
    >
      <div className="overflow-hidden rounded-[10px] border border-destructive-border">
        {offers(CATALOG_MOVE) && (
          <div className="flex flex-wrap items-center justify-between gap-4 border-b border-destructive-border/60 px-4 py-3.5">
            <div className="min-w-0">
              <div className="text-[13px] font-medium">Move to another organization</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                Its repositories, tasks, agents, and the connections it owns go with it.
              </div>
            </div>
            <div className="flex items-center gap-2">
              <Select
                aria-label="New owner"
                value={target}
                onChange={(event) => setTarget(event.target.value)}
                className="h-8 w-[220px]"
              >
                <option value="">Choose an organization</option>
                {others.map((organization) => (
                  <option key={organization.id} value={organization.id}>
                    {organization.name}
                  </option>
                ))}
              </Select>
              <Button variant="danger" size="lg" disabled={!target} onClick={() => setMoving(true)}>
                Preview move
              </Button>
            </div>
          </div>
        )}
        {offers(CATALOG_DELETE) && (
          <div className="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
              <div className="text-[13px] font-medium">Delete project</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                Removes its repositories and tasks. The change log keeps every event.
              </div>
            </div>
            <Button variant="danger" size="lg" onClick={() => setDeleting(true)}>
              Delete {project.name}…
            </Button>
          </div>
        )}
      </div>
      <OperationDialog open={moving} onOpenChange={setMoving} destructive>
        {(done) => (
          <MoveProject project={project} target={target} targetName={targetName} onDone={done} />
        )}
      </OperationDialog>
      <OperationDialog open={deleting} onOpenChange={setDeleting} destructive>
        {(done) => <DeleteProject project={project} onDone={done} />}
      </OperationDialog>
    </Section>
  );
}

function MoveProject({
  project,
  target,
  targetName,
  onDone,
}: {
  project: ProjectResponse;
  target: string;
  targetName: string;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [key] = useState(() => newIdempotencyKey(CATALOG_MOVE.id));
  // Read when the dialog opens, so what it lists is never a guess.
  const preview = useQuery({
    queryKey: ["move", "project", project.id, target],
    queryFn: ({ signal }) =>
      api.get<MoveReport>(`/v1/projects/${project.id}/move`, { organization_id: target }, signal),
    staleTime: 0,
    gcTime: 0,
  });
  const report = preview.data;
  const move = useMutation({
    mutationFn: () =>
      api.post<MoveReport>(
        `/v1/projects/${project.id}/move`,
        {
          owner: { owner_type: "organization", owner_id: target },
          force: (report?.detached.length ?? 0) > 0,
        },
        key,
      ),
    onSuccess: () => {
      toast.success(`${project.name} moved to ${targetName}`);
      void queryClient.invalidateQueries({ queryKey: scopes.projects });
      void queryClient.invalidateQueries({ queryKey: scopes.repositories });
      onDone();
    },
  });
  const blocked = (report?.blockers.length ?? 0) > 0;

  return (
    <>
      <AlertDialogTitle>
        Move {project.name} to {targetName}?
      </AlertDialogTitle>
      {preview.isPending ? (
        <AlertDialogDescription>Asking the API what the move would change…</AlertDialogDescription>
      ) : preview.isError ? (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(preview.error)}
        </p>
      ) : blocked ? (
        <>
          <AlertDialogDescription>The move cannot happen now:</AlertDialogDescription>
          <ul className="m-0 flex flex-col gap-1 rounded-lg border border-border bg-panel py-2 pr-2.5 pl-6 text-xs">
            {report?.blockers.map((blocker) => (
              <li key={blocker}>{blocker}</li>
            ))}
          </ul>
        </>
      ) : report?.detached.length ? (
        <>
          <AlertDialogDescription>
            Moving detaches what {targetName} may not use:
          </AlertDialogDescription>
          <ul className="m-0 flex flex-col gap-1 rounded-lg border border-border bg-panel py-2 pr-2.5 pl-6 text-xs">
            {report.detached.map((item) => (
              <li key={`${item.resource}:${item.id}`}>
                <span className="font-mono">{item.name}</span> ({item.resource}) loses {item.loses}
              </li>
            ))}
          </ul>
        </>
      ) : (
        <AlertDialogDescription>
          Nothing is detached: everything it uses moves with it.
        </AlertDialogDescription>
      )}
      <CommandLine>
        magentos move project {project.id} --organization-id {target}
        {report?.detached.length ? " --force" : ""}
      </CommandLine>
      <OperationError call={move} />
      <OperationFooter
        call={move}
        onConfirm={() => move.mutate()}
        label={report?.detached.length ? "Move and detach" : "Move project"}
        retryLabel="Retry move"
        variant="danger-solid"
        disabled={!report || blocked}
      />
    </>
  );
}

function DeleteProject({ project, onDone }: { project: ProjectResponse; onDone: () => void }) {
  const queryClient = useQueryClient();
  const { setProject, projects } = useWorkspace();
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(CATALOG_DELETE.id));
  const tree = useTree("project", project.id, true);
  const counts = tree.data ? descendantCounts(tree.data.root) : {};
  const owned = Object.values(counts).some((count) => (count ?? 0) > 0);
  const remove = useMutation({
    mutationFn: () =>
      api.delete<DeleteResourceResponse>(`/v1/projects/${project.id}`, key, {
        force: owned ? true : undefined,
      }),
    onSuccess: () => {
      toast.success(`${project.name} deleted`);
      const next = projects.find((candidate) => candidate.id !== project.id);
      if (next) setProject(next.id);
      void queryClient.invalidateQueries({ queryKey: scopes.projects });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Delete {project.name} for good?</AlertDialogTitle>
      <AlertDialogDescription>
        This cannot be undone. These records go with it:
      </AlertDialogDescription>
      <ul className="m-0 flex list-none flex-col gap-1.5 rounded-lg border border-border bg-panel px-2.5 py-2 text-xs">
        {tree.isPending ? (
          <li className="text-muted-foreground">Reading what the project holds…</li>
        ) : tree.isError ? (
          <li role="alert" className="text-destructive">
            {describeError(tree.error)}
          </li>
        ) : !owned ? (
          <li className="text-muted-foreground">Nothing but the project itself.</li>
        ) : (
          Object.entries(counts).map(([kind, count]) => (
            <li key={kind} className="grid grid-cols-[16px_1fr_auto] items-center gap-2">
              <span className="text-destructive" aria-hidden>
                −
              </span>
              <span className="text-foreground capitalize">{kind.replace("_", " ")}</span>
              <span className="font-mono text-muted-foreground">{count}</span>
            </li>
          ))
        )}
      </ul>
      <TypedConfirmation expected={project.name} value={typed} onChange={setTyped} />
      <CommandLine>
        magentos delete project {project.id}
        {owned ? " --force" : ""}
      </CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Delete project"
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={!tree.data || typed !== project.name}
      />
    </>
  );
}
