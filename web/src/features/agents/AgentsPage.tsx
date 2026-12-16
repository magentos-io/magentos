/**
 * Agents: every agent of the organization's projects, one card each with
 * what it is doing, the tags it matches, and its tokens, and a side panel
 * that enrolls one or gives an existing one a new token.
 */

import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useMemo, useState } from "react";
import {
  useAgentTokensOf,
  usePlacementPolicy,
  useProjectsData,
  useRunnerHosts,
  useTagsOf,
} from "@/api/queries";
import { AgentCharacter, tintOf } from "@/components/agent/AgentCharacter";
import { DisableAgentDialog } from "@/components/operations/DisableAgentDialog";
import { EnrollAgentPanel } from "@/components/operations/EnrollAgentPanel";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Select } from "@/components/ui/input";
import { StatusDot } from "@/components/ui/status-dot";
import { Tag } from "@/components/ui/tag";
import {
  ACTIVITY_LABEL,
  ACTIVITY_TONE,
  type Activity,
  activityLine,
  activityOf,
  heldBy,
  tokenSummary,
} from "@/domain/agents";
import { phaseOf } from "@/domain/atelier";
import { age } from "@/domain/format";
import { offerSummary, slotSummary } from "@/domain/placement";
import { changeIsOpen } from "@/domain/status";
import type { AgentResponse } from "@/gen/AgentResponse";
import { AGENT_DISABLE } from "@/gen/ops";
import type { RunnerHostResponse } from "@/gen/RunnerHostResponse";
import type { TagResponse } from "@/gen/TagResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { AgentRoles } from "./AgentRoles";

type Row = {
  agent: AgentResponse;
  projectName: string;
  activity: Activity;
  tasks: TaskListItem[];
};

export function AgentsPage() {
  const { can, offers, organization, projects, projectId } = useWorkspace();
  const search = useSearch({ from: "/agents" });
  const navigate = useNavigate({ from: "/agents" });
  const now = useNow(5000);
  const canManage = can(AGENT_MANAGE);
  const [disabling, setDisabling] = useState<Row | null>(null);

  const filter =
    search.project && projects.some((p) => p.id === search.project) ? search.project : "";
  const projectIds = useMemo(() => projects.map((project) => project.id), [projects]);
  const data = useProjectsData(projectIds, canManage);

  const agentsOf = (id: string): AgentResponse[] =>
    data.agents[projectIds.indexOf(id)]?.data?.agents ?? [];

  const rows: Row[] = projects.flatMap((project, index) => {
    if (filter && project.id !== filter) return [];
    const tasks = data.tasks[index]?.data?.tasks ?? [];
    const open = (data.changes[index]?.data?.changes ?? []).filter(changeIsOpen);
    return agentsOf(project.id).map((agent) => ({
      agent,
      projectName: project.name,
      activity: activityOf(agent, tasks, open, now),
      tasks,
    }));
  });
  // Agents that can still work come first; disabled ones close the list.
  rows.sort(
    (a, b) => Number(a.activity.kind === "disabled") - Number(b.activity.kind === "disabled"),
  );
  const ids = rows.map((row) => row.agent.id);
  const tags = useTagsOf("agent", ids);
  const tokens = useAgentTokensOf(ids, canManage);
  const hosts = useRunnerHosts(canManage);
  const policy = usePlacementPolicy(filter || projectId || null, canManage);
  const loading = data.agents.some((query) => query.isPending);
  const working = rows.filter((row) => row.activity.kind === "working").length;

  const enrolling = search.enroll === true && canManage && projects.length > 0;
  const preset = search.agent
    ? rows.find((row) => row.agent.id === search.agent)?.agent
    : undefined;
  const setSearch = (next: { enroll?: true; agent?: string; project?: string }) =>
    void navigate({ search: next, replace: true });
  const openPanel = (agent?: AgentResponse) =>
    setSearch({ project: search.project, enroll: true, agent: agent?.id });
  const closePanel = () => setSearch({ project: search.project });

  if (!canManage) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>Listing the agents needs the operator token.</Empty>
      </div>
    );
  }

  return (
    <div className="flex min-h-full flex-col lg:flex-row">
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex flex-wrap items-center justify-between gap-4 border-b border-border px-[clamp(16px,3vw,40px)] py-4">
          <div>
            <div className="mb-1 text-xs text-muted-foreground">
              {organization?.name ?? "Every project"}
            </div>
            <h2 className="m-0 text-lg font-semibold tracking-[-0.01em]">Enrolled agents</h2>
          </div>
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="text-xs text-muted-foreground">
              {rows.length} agent{rows.length === 1 ? "" : "s"} · {working} working
            </span>
            <label className="sr-only" htmlFor="agents-project">
              Filter by project
            </label>
            <Select
              id="agents-project"
              value={filter}
              onChange={(event) =>
                setSearch({
                  ...search,
                  project: event.target.value || undefined,
                })
              }
              className="h-8 w-44"
            >
              <option value="">All projects</option>
              {projects.map((project) => (
                <option key={project.id} value={project.id}>
                  {project.name}
                </option>
              ))}
            </Select>
            {projects.length > 0 && (
              <Button variant="primary" onClick={() => openPanel()}>
                Enroll agent
              </Button>
            )}
          </div>
        </header>

        <main className="grid content-start gap-3.5 px-[clamp(16px,3vw,40px)] pt-5 pb-10 [grid-template-columns:repeat(auto-fill,minmax(300px,1fr))]">
          {projects.length === 0 ? (
            <Empty className="col-span-full">
              No project yet: <Link to="/setup">set one up</Link>, then enroll its agents.
            </Empty>
          ) : loading && rows.length === 0 ? (
            <Empty className="col-span-full">Reading the agents…</Empty>
          ) : rows.length === 0 ? (
            <Empty className="col-span-full">
              No agent is enrolled {filter ? "in this project" : "yet"}.{" "}
              <Button variant="link" onClick={() => openPanel()}>
                Enroll one
              </Button>
              .
            </Empty>
          ) : (
            rows.map((row, index) => (
              <AgentCard
                key={row.agent.id}
                row={row}
                showProject={!filter}
                tags={tags[index]?.data?.tags}
                tokens={tokenSummary(tokens[index]?.data?.tokens, now)}
                onNewToken={() => openPanel(row.agent)}
                onDisable={offers(AGENT_DISABLE) ? () => setDisabling(row) : null}
              />
            ))
          )}
        </main>

        <section className="px-[clamp(16px,3vw,40px)] pb-10">
          <Card aria-label="Runner hosts">
            <CardHeader>
              <CardTitle>Runner hosts</CardTitle>
              <CardDescription>
                the machines these agents run on, as they report themselves
                {policy.data &&
                  ` · placement: ${policy.data.policy.strategy}${
                    policy.data.version > 0 ? ` (policy v${policy.data.version})` : " (defaults)"
                  }, ${policy.data.policy.rules.length} rule${
                    policy.data.policy.rules.length === 1 ? "" : "s"
                  }`}
              </CardDescription>
            </CardHeader>
            <RunnerHosts
              hosts={(hosts.data?.hosts ?? []).filter((host) =>
                host.agents.some((id) => ids.includes(id)),
              )}
              pending={hosts.isPending}
              now={now}
            />
          </Card>
        </section>
      </div>

      {enrolling && (
        <EnrollAgentPanel
          // A new token for another agent, or a fresh enrolment, is a new intent.
          key={preset?.id ?? "new"}
          projects={projects}
          agentsOf={agentsOf}
          initial={{
            projectId: preset?.project_id ?? (filter || projectId || projects[0]?.id || ""),
            name: preset?.name,
          }}
          onClose={closePanel}
        />
      )}
      {disabling &&
        (() => {
          const held = heldBy(disabling.agent, disabling.tasks);
          return (
            <DisableAgentDialog
              agent={disabling.agent}
              holding={held ? { id: held.id, title: held.title } : null}
              open
              onOpenChange={(open) => !open && setDisabling(null)}
            />
          );
        })()}
    </div>
  );
}

function AgentCard({
  row: { agent, projectName, activity },
  showProject,
  tags,
  tokens,
  onNewToken,
  onDisable,
}: {
  row: Row;
  showProject: boolean;
  tags: TagResponse[] | undefined;
  tokens: string;
  onNewToken: () => void;
  onDisable: (() => void) | null;
}) {
  const now = useNow(5000);
  const disabled = activity.kind === "disabled";
  const stale = activity.kind === "silent" || activity.kind === "lapsed";
  const runsOn = [agent.harness, agent.model].filter(Boolean).join(" · ");
  return (
    <article
      aria-label={agent.name}
      className={cn(
        "flex flex-col gap-3 rounded-xl border border-border bg-surface p-4",
        disabled && "opacity-60",
      )}
    >
      <div
        className="flex h-[120px] items-end justify-center rounded-lg pb-1"
        style={{ backgroundColor: `${tintOf(agent.id)}22` }}
      >
        <AgentCharacter
          phase={phaseOf(agent, activity, undefined, false)}
          tint={tintOf(agent.id)}
          size={104}
        />
      </div>
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h2 className="m-0 truncate font-mono text-[13.5px] font-medium" title={agent.id}>
            {agent.name}
          </h2>
          <div className="mt-1 truncate text-xs text-muted-foreground">
            {[showProject ? projectName : null, runsOn || "harness not declared"]
              .filter(Boolean)
              .join(" · ")}
          </div>
        </div>
        <span
          className={cn(
            "inline-flex shrink-0 items-center gap-1.5 text-xs",
            stale ? "text-status-stale" : "text-soft",
          )}
        >
          <StatusDot tone={ACTIVITY_TONE[activity.kind]} label={ACTIVITY_LABEL[activity.kind]} />
          {ACTIVITY_LABEL[activity.kind]}
        </span>
      </div>

      <Doing activity={activity} now={now} />

      {!disabled && <AgentRoles agentId={agent.id} agentName={agent.name} tags={tags} />}

      {tags && tags.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {tags.map((tag) => (
            <Tag key={tag.key} className="font-mono">
              {tag.value ? `${tag.key}=${tag.value}` : tag.key}
            </Tag>
          ))}
        </div>
      )}

      <div className="mt-auto flex items-center justify-between gap-2 border-t border-row pt-2.5 text-xs text-muted-foreground">
        <span className="truncate">{tokens}</span>
        {!disabled && (
          <span className="flex shrink-0 gap-1">
            <Button size="sm" variant="ghost" onClick={onNewToken}>
              New token
            </Button>
            {onDisable && (
              <Button size="sm" variant="ghost" onClick={onDisable}>
                Disable
              </Button>
            )}
          </span>
        )}
      </div>
    </article>
  );
}

/** What the agent is doing, linked to the task or change it is about. */
function Doing({ activity, now }: { activity: Activity; now: number }) {
  const box =
    "block min-h-10 rounded-lg border border-row bg-panel px-3 py-2.5 text-[12.5px] leading-[18px] text-soft";
  const line = activityLine(activity, now);
  if ("task" in activity) {
    return (
      <Link
        to="/tasks/$taskId"
        params={{ taskId: activity.task.id }}
        className={cn(box, "hover:text-foreground")}
      >
        {line}
      </Link>
    );
  }
  if (activity.kind === "waiting") {
    return (
      <Link
        to="/changes"
        search={{ change: activity.change.id, status: "open" }}
        className={cn(box, "hover:text-foreground")}
      >
        {line}
      </Link>
    );
  }
  return <p className={cn(box, "m-0")}>{line}</p>;
}

const HOST_ROW =
  "grid grid-cols-[minmax(120px,1fr)_minmax(140px,1fr)_120px_minmax(140px,1fr)_72px] items-center gap-2.5";

/** Each host's capacity, what its slots are doing, and what it accepts. */
function RunnerHosts({
  hosts,
  pending,
  now,
}: {
  hosts: RunnerHostResponse[];
  pending: boolean;
  now: number;
}) {
  if (pending) return <Empty>Loading the runner hosts…</Empty>;
  if (hosts.length === 0) {
    return <Empty>No agent of this project has registered a runner host yet.</Empty>;
  }
  return (
    <div className="overflow-x-auto">
      <div className="min-w-[640px]">
        <div
          className={cn(
            HOST_ROW,
            "min-h-[30px] border-b border-row px-3.5 text-[11px] font-semibold text-faint",
          )}
        >
          <span>HOST</span>
          <span>CAPACITY</span>
          <span>SLOTS</span>
          <span>ACCEPTS</span>
          <span>REPORTED</span>
        </div>
        {hosts.map((host) => (
          <div
            key={host.id}
            className={cn(
              HOST_ROW,
              "min-h-10 border-b border-row px-3.5 text-[13px] last:border-b-0",
            )}
          >
            <span className="truncate text-foreground" title={host.id}>
              {host.name}
            </span>
            <span className="truncate font-mono text-xs text-muted-foreground">
              {Object.entries(host.capacity)
                .map(([name, amount]) => `${name} ${amount}`)
                .join(" · ") || "—"}
            </span>
            <span className={cn("text-xs", host.availability ? "text-soft" : "text-status-stale")}>
              {slotSummary(host.availability)}
            </span>
            <span className="truncate text-xs text-muted-foreground">
              {offerSummary(host.offer)}
            </span>
            <span className="font-mono text-xs text-faint">
              {age(host.availability?.reported_at ?? host.reported_at, now)}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
