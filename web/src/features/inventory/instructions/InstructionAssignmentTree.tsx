/**
 * Where an instruction goes, as a tree: the organization, its projects, and
 * under each project its repositories and agents. Unlike skills, an
 * instruction can be assigned to the organization itself, and only there
 * locked: no project, repository, or agent may then replace its block
 * (docs/INSTRUCTIONS.md). The API refuses what the lock forbids, with
 * `INSTRUCTION_LOCKED`, and this tree shows the refusal as it comes.
 */
import { useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useAgents, useInstructionAssignments, useRepositories } from "@/api/queries";
import { CARD } from "@/components/ui/layout";
import { Tag } from "@/components/ui/tag";
import { type InstructionReach, instructionReach } from "@/domain/instructions";
import type { InstructionAssignment } from "@/gen/InstructionAssignment";
import type { InstructionResponse } from "@/gen/InstructionResponse";
import type { InstructionScope } from "@/gen/InstructionScope";
import { INSTRUCTION_ASSIGN, INSTRUCTION_LOCK, INSTRUCTION_UNASSIGN } from "@/gen/ops";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

type Change = (
  scope: InstructionScope,
  id: string,
  assign: boolean,
  locked?: boolean,
) => Promise<void>;

export function InstructionAssignmentTree({ instruction }: { instruction: InstructionResponse }) {
  const client = useQueryClient();
  const { organization, projects } = useWorkspace();
  const assignments = useInstructionAssignments(instruction.id);
  const [failure, setFailure] = useState<string | null>(null);
  const held: InstructionAssignment[] = assignments.data?.assignments ?? [];
  const organizationId = instruction.organization_id;
  const atOrganization = held.find(
    (assignment) => assignment.scope === "organization" && assignment.scope_id === organizationId,
  );

  const change: Change = async (scope, id, assign, locked = false) => {
    setFailure(null);
    try {
      await (assign
        ? api.post(
            `/v1/instructions/${instruction.id}/assignments`,
            { scope, scope_id: id, locked },
            newIdempotencyKey(locked ? INSTRUCTION_LOCK.id : INSTRUCTION_ASSIGN.id),
          )
        : api.delete(
            `/v1/instructions/${instruction.id}/assignments/${scope}/${id}`,
            newIdempotencyKey(INSTRUCTION_UNASSIGN.id),
          ));
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      await client.invalidateQueries({ queryKey: keys.instructions(organizationId) });
      await client.invalidateQueries({ queryKey: keys.instructionAssignments(instruction.id) });
    }
  };

  const place = (scope: InstructionScope, id: string, project?: string) => ({
    scope,
    id,
    organization: organizationId,
    ...(project ? { project } : {}),
  });
  return (
    <section aria-label="Assignments" className="flex flex-col gap-2">
      <h3 className="m-0 text-[13px] font-semibold">
        Assigned to{" "}
        <span className="font-normal text-muted-foreground">· {held.length} node(s)</span>
      </h3>
      {instruction.status === "draft" && (
        <p className="m-0 text-[11px] text-muted-foreground">
          A draft is not delivered, even when assigned.
        </p>
      )}
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      <div className={`${CARD} flex flex-col p-2`}>
        <Row
          depth={0}
          kind="Organization"
          label={organization?.name ?? "Organization"}
          reach={atOrganization ? "direct" : "none"}
          checked={atOrganization !== undefined}
          onToggle={(next) => change("organization", organizationId, next)}
        >
          {atOrganization && (
            <label className="ml-auto flex items-center gap-1.5 text-[11px] text-soft">
              <input
                type="checkbox"
                aria-label={`Lock ${instruction.name} at the organization`}
                checked={atOrganization.locked}
                onChange={(event) =>
                  change("organization", organizationId, true, event.target.checked)
                }
              />
              Lock
            </label>
          )}
        </Row>
        {atOrganization?.locked && (
          <p className="m-0 px-8 py-1 text-[11px] text-muted-foreground">
            Locked: no project, repository, or agent may replace this block.
          </p>
        )}
        {projects.length === 0 && (
          <p className="m-0 px-8 py-1 text-xs text-muted-foreground">No projects yet.</p>
        )}
        {projects.map((project) => (
          <ProjectNode
            key={project.id}
            project={project}
            reachOf={(scope, id) => instructionReach(held, place(scope, id, project.id))}
            change={change}
          />
        ))}
      </div>
    </section>
  );
}

function ProjectNode({
  project,
  reachOf,
  change,
}: {
  project: { id: string; name: string };
  reachOf: (scope: InstructionScope, id: string) => InstructionReach;
  change: Change;
}) {
  const [open, setOpen] = useState(false);
  const reach = reachOf("project", project.id);
  const repositories = useRepositories(open ? project.id : null);
  const agents = useAgents(project.id, open);
  const children = [
    ...(repositories.data?.repositories ?? []).map((repository) => ({
      scope: "repository" as const,
      ...repository,
    })),
    ...(agents.data?.agents ?? []).map((agent) => ({ scope: "agent" as const, ...agent })),
  ];
  return (
    <>
      <Row
        depth={1}
        kind="Project"
        label={project.name}
        reach={reach}
        open={open}
        onOpen={() => setOpen(!open)}
        checked={reach === "direct"}
        onToggle={(next) => change("project", project.id, next)}
      />
      {open && children.length === 0 && (
        <p className="m-0 px-14 py-1 text-xs text-muted-foreground">
          {repositories.isPending || agents.isPending ? "Loading…" : "No repositories or agents."}
        </p>
      )}
      {open &&
        children.map((child) => {
          const childReach = reachOf(child.scope, child.id);
          return (
            <Row
              key={child.id}
              depth={2}
              kind={child.scope === "repository" ? "Repository" : "Agent"}
              label={child.name}
              reach={childReach}
              checked={childReach === "direct"}
              onToggle={(next) => change(child.scope, child.id, next)}
            />
          );
        })}
    </>
  );
}

const INDENT = ["pl-2", "pl-7", "pl-12"];

function Row({
  depth,
  kind,
  label,
  reach,
  open,
  onOpen,
  checked,
  onToggle,
  children,
}: {
  depth: number;
  kind: string;
  label: string;
  reach?: InstructionReach;
  open?: boolean;
  onOpen?: () => void;
  checked?: boolean;
  onToggle?: (next: boolean) => void;
  children?: ReactNode;
}) {
  return (
    <div
      className={cn(
        "flex min-h-9 items-center gap-2 rounded-md py-1 pr-2 text-xs hover:bg-surface-2",
        INDENT[depth],
      )}
    >
      {onOpen ? (
        <button
          type="button"
          aria-label={`${open ? "Collapse" : "Expand"} ${label}`}
          onClick={onOpen}
          className="flex size-5 cursor-pointer items-center justify-center border-0 bg-transparent p-0 text-muted-foreground"
        >
          {open ? <ChevronDown className="size-4" /> : <ChevronRight className="size-4" />}
        </button>
      ) : (
        <span className="size-5" aria-hidden />
      )}
      {onToggle && (
        <input
          type="checkbox"
          aria-label={`Assign to ${kind.toLowerCase()} ${label}`}
          checked={checked ?? false}
          onChange={(event) => onToggle(event.target.checked)}
        />
      )}
      <span className="text-[10px] tracking-wide text-muted-foreground uppercase">{kind}</span>
      <span className="min-w-0 truncate font-semibold">{label}</span>
      {reach === "inherited" && <Tag>from above</Tag>}
      {reach === "direct" && <Tag className="border-status-done text-status-done">assigned</Tag>}
      {children}
    </div>
  );
}
