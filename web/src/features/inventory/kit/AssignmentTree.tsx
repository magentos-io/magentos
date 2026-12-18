/**
 * Where a text goes, as a tree: the organization, its projects, and under each
 * project its repositories and agents. A node says whether the text gets there
 * directly, from above, or not at all. Each kind says which nodes take an
 * assignment and how it is sent; the tree only draws and asks.
 */
import {
  Bot,
  Building2,
  Check,
  ChevronRight,
  CornerDownRight,
  FolderGit2,
  FolderKanban,
  Info,
  Lock,
  LockOpen,
  type LucideIcon,
} from "lucide-react";
import { type ReactNode, useState } from "react";
import { useAgents, useRepositories } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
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
  const organizationName = organization?.name ?? "Organization";
  const atOrganization = source.organization
    ? source.held.find(
        (assignment) =>
          assignment.scope === "organization" && assignment.scope_id === organizationId,
      )
    : undefined;
  const unassigned = projects.filter((project) => source.reach("project", project.id) === "none");
  const count = source.held.length;
  return (
    <section aria-label="Assignments" className="flex flex-col gap-4">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <p className="m-0 text-[13px] font-semibold">
            {count === 0
              ? "Not assigned yet"
              : `Assigned to ${count} ${count === 1 ? "place" : "places"}`}
          </p>
          <p className="m-0 text-xs text-muted-foreground">
            {count === 0
              ? "Switch on the places whose agents should receive it. What is under a place receives it too."
              : "What is under them receives it too."}
          </p>
        </div>
        <div className="flex gap-1.5">
          {count > 0 && (
            <Button
              size="sm"
              variant="ghost"
              onClick={async () => {
                for (const assignment of source.held) {
                  await source.change(assignment.scope, assignment.scope_id, false);
                }
              }}
            >
              Remove all
            </Button>
          )}
          {unassigned.length > 0 && (
            <Button
              size="sm"
              variant="outline"
              onClick={async () => {
                for (const project of unassigned) await source.change("project", project.id, true);
              }}
            >
              Assign to every project
            </Button>
          )}
        </div>
      </header>
      {draft && (
        <p className="m-0 flex items-start gap-2 rounded-lg border border-status-validating/30 bg-status-validating/5 px-3 py-2 text-xs">
          <Info className="mt-px size-3.5 shrink-0 text-status-validating" aria-hidden />A draft is
          not delivered, even when assigned: approve it to send it where it is switched on.
        </p>
      )}
      <Failure>{source.failure}</Failure>
      <div className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-surface">
        {source.organization ? (
          <div>
            <Row
              icon={Building2}
              kind="Organization"
              label={organizationName}
              detail={`${projects.length} ${projects.length === 1 ? "project" : "projects"}`}
              reach={atOrganization ? "direct" : "none"}
              checked={atOrganization !== undefined}
              onToggle={(next) => source.change("organization", organizationId, next)}
            >
              {atOrganization && source.organization.lockable && (
                <LockToggle
                  label={`Lock ${source.organization.subject} at the organization`}
                  locked={atOrganization.locked ?? false}
                  onChange={(locked) => source.change("organization", organizationId, true, locked)}
                />
              )}
            </Row>
            {atOrganization?.locked && (
              <p className="m-0 flex items-center gap-2 bg-status-validating/5 py-2 pr-3 pl-14 text-[11px] text-soft">
                <Lock className="size-3 text-status-validating" aria-hidden />
                Locked: no project, repository, or agent may replace this block.
              </p>
            )}
          </div>
        ) : (
          <Row
            icon={Building2}
            kind="Organization"
            label={organizationName}
            detail={`${projects.length} ${projects.length === 1 ? "project" : "projects"}`}
          />
        )}
        {projects.length === 0 && (
          <p className="m-0 px-3 py-3 pl-14 text-xs text-muted-foreground">No projects yet.</p>
        )}
        {projects.map((project) => (
          <ProjectNode
            key={project.id}
            project={project}
            source={source}
            organizationName={organizationName}
          />
        ))}
      </div>
    </section>
  );
}

function ProjectNode({
  project,
  source,
  organizationName,
}: {
  project: { id: string; name: string };
  source: AssignmentSource;
  organizationName: string;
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
  const loading = repositories.isPending || agents.isPending;
  return (
    <div>
      <Row
        icon={FolderKanban}
        kind="Project"
        label={project.name}
        detail={open && !loading ? countOf(children) : undefined}
        reach={reach}
        from={organizationName}
        open={open}
        onOpen={() => setOpen(!open)}
        checked={reach === "direct"}
        onToggle={(next) => source.change("project", project.id, next)}
      />
      {open && (
        <div className="relative pb-1.5 before:absolute before:top-0 before:bottom-3 before:left-[4.25rem] before:w-px before:bg-border">
          {children.length === 0 && (
            <p className="m-0 py-2 pr-3 pl-[5.5rem] text-xs text-muted-foreground">
              {loading ? "Loading…" : "No repositories or agents."}
            </p>
          )}
          {children.map((child) => {
            const childReach = source.reach(child.scope, child.id, project.id);
            return (
              <Row
                key={child.id}
                nested
                icon={child.scope === "repository" ? FolderGit2 : Bot}
                kind={child.scope === "repository" ? "Repository" : "Agent"}
                label={child.name}
                reach={childReach}
                from={reach === "direct" ? project.name : organizationName}
                checked={childReach === "direct"}
                onToggle={(next) => source.change(child.scope, child.id, next)}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}

function countOf(children: readonly { scope: "repository" | "agent" }[]): string {
  const repositories = children.filter((child) => child.scope === "repository").length;
  const agents = children.length - repositories;
  return [
    `${repositories} ${repositories === 1 ? "repository" : "repositories"}`,
    `${agents} ${agents === 1 ? "agent" : "agents"}`,
  ].join(", ");
}

function Row({
  icon: Icon,
  kind,
  label,
  detail,
  reach = "none",
  from,
  nested,
  open,
  onOpen,
  checked,
  onToggle,
  children,
}: {
  icon: LucideIcon;
  kind: string;
  label: string;
  detail?: string;
  reach?: Reach;
  /** The node it comes from when inherited. */
  from?: string;
  nested?: boolean;
  open?: boolean;
  onOpen?: () => void;
  checked?: boolean;
  onToggle?: (next: boolean) => Promise<void>;
  children?: ReactNode;
}) {
  const [busy, setBusy] = useState(false);
  return (
    <div
      className={cn(
        "flex min-h-14 items-center gap-3 pr-4 transition-colors hover:bg-surface-2/50",
        nested ? "min-h-12 pl-[5.5rem]" : "pl-3",
      )}
    >
      {!nested &&
        (onOpen ? (
          <button
            type="button"
            aria-label={`${open ? "Collapse" : "Expand"} ${label}`}
            aria-expanded={open}
            onClick={onOpen}
            className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent p-0 text-muted-foreground hover:bg-surface-2 hover:text-foreground"
          >
            <ChevronRight
              className={cn("size-4 transition-transform duration-150", open && "rotate-90")}
            />
          </button>
        ) : (
          <span className="size-6 shrink-0" aria-hidden />
        ))}
      <span
        className={cn(
          "flex shrink-0 items-center justify-center rounded-lg border transition-colors",
          nested ? "size-7" : "size-8",
          reach === "direct" && "border-primary/25 bg-primary/10 text-primary",
          reach === "inherited" && "border-border bg-surface-2 text-foreground",
          reach === "none" && "border-border bg-surface-2 text-muted-foreground",
        )}
        aria-hidden
      >
        <Icon className={nested ? "size-3.5" : "size-4"} />
      </span>
      <div className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[13px] font-medium">{label}</span>
        <span className="truncate text-[11px] text-muted-foreground">
          {detail ? `${kind} · ${detail}` : kind}
        </span>
      </div>
      {reach === "direct" && (
        <span className="inline-flex items-center gap-1 rounded-full bg-status-done/10 px-2 py-0.5 text-[11px] font-medium text-status-done">
          <Check className="size-3" aria-hidden />
          Assigned
        </span>
      )}
      {reach === "inherited" && (
        <span className="inline-flex max-w-48 items-center gap-1 rounded-full bg-surface-2 px-2 py-0.5 text-[11px] text-soft">
          <CornerDownRight className="size-3 shrink-0" aria-hidden />
          <span className="truncate">From {from ?? "above"}</span>
        </span>
      )}
      {children}
      {onToggle && (
        <Switch
          aria-label={`Assign to ${kind.toLowerCase()} ${label}`}
          checked={checked ?? false}
          disabled={busy}
          onCheckedChange={async (next) => {
            setBusy(true);
            try {
              await onToggle(next);
            } finally {
              setBusy(false);
            }
          }}
        />
      )}
    </div>
  );
}

function LockToggle({
  label,
  locked,
  onChange,
}: {
  label: string;
  locked: boolean;
  onChange: (locked: boolean) => Promise<void>;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={locked}
      onClick={() => onChange(!locked)}
      className={cn(
        "inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[11px] font-medium transition-colors",
        locked
          ? "border-status-validating/40 bg-status-validating/10 text-status-validating"
          : "border-border-strong bg-surface text-soft hover:bg-surface-2 hover:text-foreground",
      )}
    >
      {locked ? <Lock className="size-3" /> : <LockOpen className="size-3" />}
      {locked ? "Locked" : "Lock"}
    </button>
  );
}
