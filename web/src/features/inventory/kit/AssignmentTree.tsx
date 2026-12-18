/**
 * Where a text goes, as a tree: the organization, its projects, and under each
 * project its repositories and agents. A node says whether the text gets there
 * directly, from above, or not at all. Each kind says which nodes take an
 * assignment and how it is sent; the tree only draws and asks.
 */
import { ChevronDown, ChevronRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useAgents, useRepositories } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/tag";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";
import { Failure } from "./parts";

export type AssignScope = "organization" | "project" | "repository" | "agent";
export type Reach = "direct" | "inherited" | "none";

/** What a kind tells the tree about one text's assignments. */
export type AssignmentSource = {
  /** The assignments held, at least one per node. */
  held: readonly { scope: AssignScope; scope_id: string; locked?: boolean }[];
  /** How the text reaches a node: `project` is the project a repository or an agent is in. */
  reach: (scope: AssignScope, id: string, project?: string) => Reach;
  /** Assigns or unassigns a node; `locked` only at the organization. Settles once refreshed. */
  change: (scope: AssignScope, id: string, assign: boolean, locked?: boolean) => Promise<void>;
  /** The organization takes an assignment, and then a lock. */
  organization?: { lockable: boolean; subject: string };
  failure: string | null;
};

export function AssignmentTree({
  source,
  draft,
}: {
  source: AssignmentSource;
  /** A draft is not delivered, even when assigned: the tree says so. */
  draft: boolean;
}) {
  const { organization, projects } = useWorkspace();
  const organizationId = organization?.id ?? "";
  const atOrganization = source.organization
    ? source.held.find(
        (assignment) =>
          assignment.scope === "organization" && assignment.scope_id === organizationId,
      )
    : undefined;
  const unassigned = projects.filter((project) => source.reach("project", project.id) === "none");
  return (
    <section aria-label="Assignments" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="m-0 text-xs text-muted-foreground">
          {source.held.length === 0
            ? "Assigned nowhere yet. Tick the places whose agents should receive it."
            : `Assigned directly to ${source.held.length} place(s); what is under them receives it too.`}
        </p>
        <div className="flex gap-2">
          <Button
            size="sm"
            disabled={unassigned.length === 0}
            onClick={async () => {
              for (const project of unassigned) await source.change("project", project.id, true);
            }}
          >
            Assign to every project
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={source.held.length === 0}
            onClick={async () => {
              for (const assignment of source.held) {
                await source.change(assignment.scope, assignment.scope_id, false);
              }
            }}
          >
            Remove all
          </Button>
        </div>
      </div>
      {draft && (
        <p className="m-0 rounded-lg bg-status-validating/10 px-3 py-2 text-xs">
          A draft is not delivered, even when assigned: approve it to send it where it is ticked.
        </p>
      )}
      <Failure>{source.failure}</Failure>
      <div className="flex flex-col rounded-xl border border-border bg-surface p-1.5">
        {source.organization ? (
          <Row
            depth={0}
            kind="Organization"
            label={organization?.name ?? "Organization"}
            reach={atOrganization ? "direct" : "none"}
            checked={atOrganization !== undefined}
            onToggle={(next) => source.change("organization", organizationId, next)}
          >
            {atOrganization && source.organization.lockable && (
              <label className="ml-auto flex items-center gap-1.5 text-[11px] text-soft">
                <input
                  type="checkbox"
                  aria-label={`Lock ${source.organization.subject} at the organization`}
                  checked={atOrganization.locked ?? false}
                  onChange={(event) =>
                    source.change("organization", organizationId, true, event.target.checked)
                  }
                />
                Lock
              </label>
            )}
          </Row>
        ) : (
          <Row depth={0} kind="Organization" label={organization?.name ?? "Organization"}>
            <span className="text-[11px] text-muted-foreground">{projects.length} project(s)</span>
          </Row>
        )}
        {atOrganization?.locked && (
          <p className="m-0 px-8 py-1 text-[11px] text-muted-foreground">
            Locked: no project, repository, or agent may replace this block.
          </p>
        )}
        {projects.length === 0 && (
          <p className="m-0 px-8 py-1 text-xs text-muted-foreground">No projects yet.</p>
        )}
        {projects.map((project) => (
          <ProjectNode key={project.id} project={project} source={source} />
        ))}
      </div>
    </section>
  );
}

function ProjectNode({
  project,
  source,
}: {
  project: { id: string; name: string };
  source: AssignmentSource;
}) {
  const [open, setOpen] = useState(false);
  const reach = source.reach("project", project.id);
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
        onToggle={(next) => source.change("project", project.id, next)}
      />
      {open && children.length === 0 && (
        <p className="m-0 px-14 py-1 text-xs text-muted-foreground">
          {repositories.isPending || agents.isPending ? "Loading…" : "No repositories or agents."}
        </p>
      )}
      {open &&
        children.map((child) => {
          const childReach = source.reach(child.scope, child.id, project.id);
          return (
            <Row
              key={child.id}
              depth={2}
              kind={child.scope === "repository" ? "Repository" : "Agent"}
              label={child.name}
              reach={childReach}
              checked={childReach === "direct"}
              onToggle={(next) => source.change(child.scope, child.id, next)}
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
          aria-expanded={open}
          onClick={onOpen}
          className="flex size-5 cursor-pointer items-center justify-center rounded border-0 bg-transparent p-0 text-muted-foreground hover:bg-surface"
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
