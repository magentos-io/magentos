/**
 * Where a skill goes, as a tree: the organization, its projects, and under
 * each project its repositories and agents. A project's skills reach its
 * repositories and agents, so a node says whether the skill gets there
 * directly, through its project, or not at all (docs/SKILLS.md).
 */
import { useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useAgents, useRepositories, useSkillAssignments } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { CARD } from "@/components/ui/layout";
import { Tag } from "@/components/ui/tag";
import { countByScope, type Reach, reachOf } from "@/domain/skills";
import type { SkillResponse } from "@/gen/SkillResponse";
import type { SkillScope } from "@/gen/SkillScope";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

type Held = { scope: SkillScope; scope_id: string }[];
type Change = (scope: SkillScope, id: string, assign: boolean) => Promise<void>;

export function AssignmentTree({ skill }: { skill: SkillResponse }) {
  const client = useQueryClient();
  const { organization, projects } = useWorkspace();
  const assignments = useSkillAssignments(skill.id);
  const [failure, setFailure] = useState<string | null>(null);
  const held: Held = assignments.data?.assignments ?? [];
  const counts = countByScope(held);

  const change: Change = async (scope, id, assign) => {
    setFailure(null);
    try {
      await (assign
        ? api.post(
            `/v1/skills/${skill.id}/assignments`,
            { scope, scope_id: id },
            newIdempotencyKey("io.magentos.skill.assign"),
          )
        : api.delete(
            `/v1/skills/${skill.id}/assignments/${scope}/${id}`,
            newIdempotencyKey("io.magentos.skill.unassign"),
          ));
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      await client.invalidateQueries({ queryKey: keys.skillAssignments(skill.id) });
    }
  };

  const unassigned = projects.filter(
    (project) => reachOf(held, place("project", project.id, project.id)) === "none",
  );
  return (
    <section aria-label="Assignments" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="m-0 text-[13px] font-semibold">
          Assigned to{" "}
          <span className="font-normal text-muted-foreground">
            · {counts.project} project(s), {counts.repository} repository(ies), {counts.agent}{" "}
            agent(s)
          </span>
        </h3>
        <div className="flex gap-2">
          <Button
            size="sm"
            disabled={unassigned.length === 0}
            onClick={async () => {
              for (const project of unassigned) await change("project", project.id, true);
            }}
          >
            Assign to every project
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={held.length === 0}
            onClick={async () => {
              for (const assignment of held) {
                await change(assignment.scope, assignment.scope_id, false);
              }
            }}
          >
            Remove all
          </Button>
        </div>
      </div>
      {skill.status === "draft" && (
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
        <Row depth={0} label={organization?.name ?? "Organization"} kind="Organization">
          <span className="text-[11px] text-muted-foreground">{projects.length} project(s)</span>
        </Row>
        {projects.length === 0 && (
          <p className="m-0 px-8 py-1 text-xs text-muted-foreground">No projects yet.</p>
        )}
        {projects.map((project) => (
          <ProjectNode key={project.id} project={project} held={held} change={change} />
        ))}
      </div>
    </section>
  );
}

const place = (scope: SkillScope, id: string, project: string) => ({ scope, id, project });

function ProjectNode({
  project,
  held,
  change,
}: {
  project: { id: string; name: string };
  held: Held;
  change: Change;
}) {
  const [open, setOpen] = useState(false);
  const reach = reachOf(held, place("project", project.id, project.id));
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
      {open && <ProjectChildren project={project.id} held={held} change={change} />}
    </>
  );
}

function ProjectChildren({
  project,
  held,
  change,
}: {
  project: string;
  held: Held;
  change: Change;
}) {
  const repositories = useRepositories(project);
  const agents = useAgents(project, true);
  const repositoryList = repositories.data?.repositories ?? [];
  const agentList = agents.data?.agents ?? [];
  return (
    <>
      {repositoryList.length === 0 && agentList.length === 0 && (
        <p className="m-0 px-14 py-1 text-xs text-muted-foreground">
          {repositories.isPending || agents.isPending ? "Loading…" : "No repositories or agents."}
        </p>
      )}
      {repositoryList.map((repository) => {
        const reach = reachOf(held, place("repository", repository.id, project));
        return (
          <Row
            key={repository.id}
            depth={2}
            kind="Repository"
            label={repository.name}
            reach={reach}
            checked={reach === "direct"}
            onToggle={(next) => change("repository", repository.id, next)}
          />
        );
      })}
      {agentList.map((agent) => {
        const reach = reachOf(held, place("agent", agent.id, project));
        return (
          <Row
            key={agent.id}
            depth={2}
            kind="Agent"
            label={agent.name}
            reach={reach}
            checked={reach === "direct"}
            onToggle={(next) => change("agent", agent.id, next)}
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
  reach?: Reach;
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
      {reach === "inherited" && <Tag>via its project</Tag>}
      {reach === "direct" && <Tag className="border-status-done text-status-done">assigned</Tag>}
      {children}
    </div>
  );
}
