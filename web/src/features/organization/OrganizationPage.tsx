/**
 * The home of the organization the console shows: what waits on someone
 * across its projects, the projects themselves, how far its setup went, and
 * what happened last. Picking a project here scopes the rest of the console.
 */
import { Link, useNavigate } from "@tanstack/react-router";
import { ChevronDown, Plus } from "lucide-react";
import { useState } from "react";
import { useLive } from "@/api/live";
import { useConnections, useProjectsData, useSecrets } from "@/api/queries";
import { useWaiting } from "@/api/waiting";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty } from "@/components/ui/empty";
import { ACTOR_COLORS, describeCommit } from "@/domain/describe";
import { clock } from "@/domain/format";
import {
  NEED_CARDS,
  type NeedCard,
  organizationNeeds,
  setupSteps,
  summarizeProject,
} from "@/domain/organizations";
import { SECRET_SET, TASK_CREATE } from "@/gen/ops";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE, CATALOG_MANAGE, LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { NewProjectDialog } from "./NewProjectDialog";

const NEED_TONE: Record<NeedCard, string> = {
  lease: "bg-status-stale",
  approve: "bg-status-proposed",
  failed: "bg-destructive",
  review: "bg-status-validating",
};

type CreateTarget = "/connections" | "/agents" | "/secrets" | "/setup" | "/tasks";

/** What "Create" offers: only what a screen of the console does today. */
const CREATE: {
  label: string;
  sub: string;
  to: CreateTarget;
  hash?: string;
  capability: string;
}[] = [
  {
    label: "Organization",
    sub: "Set up with a connection, a project, an agent",
    to: "/setup",
    capability: CATALOG_MANAGE,
  },
  {
    label: "Task",
    sub: "From an issue, in the current project",
    to: "/tasks",
    capability: TASK_CREATE.capability,
  },
  {
    label: "Repository",
    sub: "Register one a connection reaches",
    to: "/connections",
    capability: CATALOG_MANAGE,
  },
  {
    label: "Git connection",
    sub: "GitHub through OAuth",
    to: "/connections",
    capability: CATALOG_MANAGE,
  },
  {
    label: "Agent",
    sub: "Enroll and mint a token",
    to: "/agents",
    capability: AGENT_MANAGE,
  },
  {
    label: "Secret",
    sub: "Shared by the organization's projects",
    to: "/secrets",
    capability: SECRET_SET.capability,
  },
];

export function OrganizationPage() {
  const workspace = useWorkspace();
  const { organization, projects, setProject, can } = workspace;
  const navigate = useNavigate();
  const [creatingProject, setCreatingProject] = useState(false);
  const canCreateProject = organization !== null && can(CATALOG_MANAGE);
  const now = useNow(5000);
  const waiting = useWaiting(now);
  const ids = projects.map((project) => project.id);
  const data = useProjectsData(ids, can(AGENT_MANAGE));
  const connections = useConnections(can(CATALOG_MANAGE));
  const secrets = useSecrets("organizations", organization?.id ?? null, can(CATALOG_MANAGE));

  const open = (projectId: string, to: "/" | "/project" | "/tasks") => {
    setProject(projectId);
    void navigate({ to });
  };

  const loaded = (index: number) => ({
    projectId: ids[index] ?? "",
    tasks: data.tasks[index]?.data?.tasks ?? [],
    changes: data.changes[index]?.data?.changes ?? [],
  });
  const needs = organizationNeeds(
    ids.map((_, index) => loaded(index)),
    now,
    waiting,
  );
  const needsLoading = data.tasks.some((query) => query.isPending);

  const summaries = projects.map((project, index) =>
    summarizeProject(
      project,
      {
        tasks: data.tasks[index]?.data?.tasks,
        repositories: data.repositories[index]?.data?.repositories.length,
        agents: data.agents[index]?.data?.agents.filter((agent) => !agent.disabled_at).length,
      },
      now,
    ),
  );
  const sum = (values: (number | null)[]) => values.reduce<number>((a, b) => a + (b ?? 0), 0);
  // Connections the organization or one of its projects owns.
  const owned = (connections.data?.connections ?? []).filter(
    ({ owner }) =>
      (owner.owner_type === "organization" && owner.owner_id === organization?.id) ||
      (owner.owner_type === "project" && ids.includes(owner.owner_id)),
  );
  const steps = setupSteps({
    connections: owned.length,
    projects: projects.length,
    repositories: sum(summaries.map((s) => s.repositories)),
    agents: sum(summaries.map((s) => s.agents)),
    secrets: secrets.isError ? null : (secrets.data?.secrets.length ?? 0),
  });
  const done = steps.filter((step) => step.done).length;

  return (
    <div className="flex flex-col">
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-border px-[22px] pt-[18px] pb-4">
        <div className="min-w-0">
          <div className="mb-1 text-xs text-muted-foreground">
            {organization ? "Organization" : "Every project you read"}
          </div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">
            {organization?.name ?? "All projects"}
          </h1>
          {organization && (
            <div className="mt-0.5 font-mono text-[11px] text-faint">{organization.mrn}</div>
          )}
        </div>
        <CreateMenu onNewProject={canCreateProject ? () => setCreatingProject(true) : null} />
      </header>
      {organization && (
        <NewProjectDialog
          organization={organization}
          open={creatingProject}
          onOpenChange={setCreatingProject}
          onCreated={(created) => setProject(created.id)}
        />
      )}

      <div className="flex max-w-[1240px] flex-col gap-6 px-[22px] pt-5 pb-12">
        <section aria-labelledby="needs-title" className="flex flex-col gap-3">
          <h2 id="needs-title" className="m-0 text-[13px] font-semibold">
            Needs you
          </h2>
          <div className="grid grid-cols-[repeat(auto-fit,minmax(210px,1fr))] gap-3">
            {NEED_CARDS.map((card) => {
              const need = needs[card.kind];
              const target = need.projectId;
              return (
                <button
                  key={card.kind}
                  type="button"
                  disabled={target === null}
                  onClick={() => target && open(target, "/")}
                  className="flex min-h-11 cursor-pointer flex-col gap-1.5 rounded-[10px] border border-border bg-card p-3.5 text-left font-[inherit] text-foreground hover:border-border-strong disabled:cursor-default disabled:hover:border-border"
                >
                  <span className="flex items-center gap-2 text-xs text-soft">
                    <span className={cn("size-2 rounded-full", NEED_TONE[card.kind])} aria-hidden />
                    {card.label}
                  </span>
                  <span className="text-2xl font-semibold tracking-[-0.02em]">
                    {needsLoading ? "…" : need.count}
                  </span>
                  <span className="text-xs text-muted-foreground">{card.text}</span>
                </button>
              );
            })}
          </div>
        </section>

        <div className="flex flex-wrap items-start gap-6">
          <Card aria-label="Projects" className="min-w-0 flex-[999_1_560px]">
            <CardHeader>
              <CardTitle>Projects</CardTitle>
              <CardDescription>
                {organization ? `owned by ${organization.name}` : "every owner"}
              </CardDescription>
              {canCreateProject && (
                <>
                  <span className="flex-1" />
                  <Button size="sm" onClick={() => setCreatingProject(true)}>
                    <Plus className="size-3.5" aria-hidden /> New project
                  </Button>
                </>
              )}
            </CardHeader>
            {projects.length === 0 ? (
              <Empty>
                No project yet.{" "}
                {canCreateProject ? (
                  <button
                    type="button"
                    className="cursor-pointer border-0 bg-transparent p-0 font-[inherit] text-link underline-offset-2 hover:underline"
                    onClick={() => setCreatingProject(true)}
                  >
                    Create the first
                  </button>
                ) : (
                  <>
                    Create one with <span className="font-mono">magentos projects create</span>.
                  </>
                )}
              </Empty>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[620px] border-collapse text-xs">
                  <thead>
                    <tr className="text-left text-[11px] font-semibold text-faint">
                      <th className="border-b border-row px-3.5 py-2 font-semibold">NAME</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">
                        REPOSITORIES
                      </th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">OPEN TASKS</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">WORKING</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">LEASE CAP</th>
                      <th className="border-b border-row px-3.5 py-2">
                        <span className="sr-only">Actions</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {summaries.map((summary) => (
                      <tr key={summary.project.id}>
                        <td className="border-b border-row px-3.5 py-2.5">
                          <button
                            type="button"
                            onClick={() => open(summary.project.id, "/")}
                            className="cursor-pointer border-0 bg-transparent p-0 text-left font-[inherit] text-[13px] font-medium text-foreground hover:underline"
                          >
                            {summary.project.name}
                          </button>
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-soft">
                          {summary.repositories ?? "…"}
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-soft">
                          {summary.openTasks ?? "…"}
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-soft">
                          <span className="inline-flex items-center gap-1.5">
                            <span
                              aria-hidden
                              className={cn(
                                "size-2 rounded-full",
                                summary.working ? "bg-status-claimed" : "bg-faint",
                              )}
                            />
                            {summary.working === null
                              ? "…"
                              : summary.agents === null
                                ? summary.working === 0
                                  ? "idle"
                                  : summary.working
                                : `${summary.working} of ${summary.agents}`}
                          </span>
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 font-mono text-muted-foreground">
                          {summary.project.max_lease_seconds}s
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-right whitespace-nowrap">
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => open(summary.project.id, "/tasks")}
                          >
                            Tasks
                          </Button>
                          {can(CATALOG_MANAGE) && (
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => open(summary.project.id, "/project")}
                            >
                              Settings
                            </Button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>

          <div className="flex min-w-0 flex-[1_1_300px] flex-col gap-6">
            {can(CATALOG_MANAGE) && organization && (
              <Card aria-label="Setup" className="p-3.5">
                <div className="mb-3 flex items-baseline justify-between">
                  <h2 className="m-0 text-[13px] font-semibold">Setup</h2>
                  <span className="text-xs text-muted-foreground">
                    {done} of {steps.length} done
                  </span>
                </div>
                <div
                  className="mb-3.5 h-1 rounded-sm bg-border"
                  role="progressbar"
                  aria-valuemin={0}
                  aria-valuemax={steps.length}
                  aria-valuenow={done}
                  aria-label="Setup progress"
                >
                  <div
                    className="h-full rounded-sm bg-primary"
                    style={{ width: `${(done / steps.length) * 100}%` }}
                  />
                </div>
                <ul className="m-0 flex list-none flex-col gap-2.5 p-0 text-xs">
                  {steps.map((step) => (
                    <li key={step.label} className="flex items-center gap-2.5">
                      <span
                        aria-hidden
                        className={cn(
                          "size-4 flex-none rounded",
                          step.done ? "bg-status-done" : "border border-border-strong",
                        )}
                      />
                      <span className="sr-only">{step.done ? "Done:" : "To do:"}</span>
                      {step.done || step.to === null ? (
                        <span className={step.done ? "text-faint line-through" : "text-foreground"}>
                          {step.label}
                        </span>
                      ) : (
                        <Link to={step.to} className="text-foreground">
                          {step.label}
                        </Link>
                      )}
                    </li>
                  ))}
                </ul>
              </Card>
            )}
            <Activity />
          </div>
        </div>
      </div>
    </div>
  );
}

function CreateMenu({ onNewProject }: { onNewProject: (() => void) | null }) {
  const { can } = useWorkspace();
  const navigate = useNavigate();
  const items = CREATE.filter((item) => can(item.capability));
  if (items.length === 0 && !onNewProject) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="lg" variant="primary">
          <Plus className="size-3.5" aria-hidden />
          Create
          <ChevronDown className="size-3.5" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-[280px]">
        {onNewProject && (
          <DropdownMenuItem onSelect={onNewProject}>
            <span className="flex flex-col">
              <span>Project</span>
              <span className="text-[11px] text-muted-foreground">
                In this organization, for repositories and agents
              </span>
            </span>
          </DropdownMenuItem>
        )}
        {items.map((item) => (
          <DropdownMenuItem
            key={item.label}
            onSelect={() =>
              void (item.to === "/tasks"
                ? navigate({ to: "/tasks", search: { new: true } })
                : item.to === "/agents"
                  ? navigate({ to: "/agents", search: { enroll: true } })
                  : navigate({ to: item.to, hash: item.hash }))
            }
          >
            <span className="flex flex-col">
              <span>{item.label}</span>
              <span className="text-[11px] text-muted-foreground">{item.sub}</span>
            </span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** The latest commits of the change log stream. */
function Activity() {
  const { can, agentName } = useWorkspace();
  const live = useLive();
  if (!can(LOG_READ)) return null;
  const commits = live.commits.slice(0, 6);
  return (
    <Card aria-label="Activity">
      <CardHeader>
        <CardTitle>Activity</CardTitle>
        <span className="flex-1" />
        {live.status === "live" && (
          <span className="flex items-center gap-1.5 text-xs text-status-done">
            <span className="size-1.5 rounded-full bg-status-done" aria-hidden />
            live
          </span>
        )}
      </CardHeader>
      {commits.length === 0 ? (
        <Empty>Waiting for the next commit…</Empty>
      ) : (
        <ol className="m-0 flex list-none flex-col p-0 py-1">
          {commits.map((commit) => {
            const line = describeCommit(commit, agentName);
            return (
              <li
                key={commit.position}
                className="grid grid-cols-[58px_1fr] gap-2 px-3.5 py-1.5 text-xs"
              >
                <span className="font-mono text-faint">{clock(commit.committed_at)}</span>
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[#e4e4e7]">{line.text}</span>
                  <span
                    className="truncate font-mono text-[11px]"
                    style={{ color: ACTOR_COLORS[line.actorKind ?? ""] ?? "var(--faint)" }}
                  >
                    {line.actor}
                  </span>
                </span>
              </li>
            );
          })}
        </ol>
      )}
      <Link to="/log" className="block px-3.5 py-2 text-xs">
        Open the change log →
      </Link>
    </Card>
  );
}
