/**
 * The task board: what is to do, in progress, to review, and done, with the
 * agent on each task in progress. A card opens its task.
 */
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useRepositories } from "@/api/queries";
import { AgentCharacter } from "@/components/agent/AgentCharacter";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { CARD, PAGE, PILL, PILL_ON } from "@/components/ui/layout";
import { COLUMNS, type Column, columnOf } from "@/domain/atelier";
import { taskLabel } from "@/domain/format";
import { leaseIsStuck } from "@/domain/status";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import { TASK_CREATE } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useWorkspace } from "@/workspace/context";
import { NewTaskPanel } from "./NewTaskPanel";

/** Done tasks shown before the rest are counted. */
const DONE_SHOWN = 8;

export const TASK_FILTERS = ["all", "running", "attention"] as const;
export type TaskFilter = (typeof TASK_FILTERS)[number];

const FILTER_LABEL: Record<TaskFilter, string> = {
  all: "All",
  running: "Running",
  attention: "Needs attention",
};

export function TasksPage() {
  const { status = "all", q = "", new: creating = false } = useSearch({ from: "/tasks" });
  const navigate = useNavigate({ from: "/tasks" });
  const { projectId, offers } = useWorkspace();
  const { tasks, openChanges, now } = useAtelier();
  const repositories = useRepositories(projectId);
  const canCreate = projectId !== null && offers(TASK_CREATE);
  const setCreating = (open: boolean) =>
    void navigate({ search: (prev) => ({ ...prev, new: open || undefined }) });

  const filter = (TASK_FILTERS as readonly string[]).includes(status)
    ? (status as TaskFilter)
    : "all";
  const needle = q.trim().toLowerCase();
  const attention = (task: TaskListItem) =>
    task.status === "blocked" ||
    task.status === "failed" ||
    leaseIsStuck(task.status, task.lease, now);
  const shown = tasks
    .filter((task) =>
      filter === "running"
        ? task.status === "claimed" || task.status === "running"
        : filter === "attention"
          ? attention(task)
          : true,
    )
    .filter(
      (task) =>
        !needle ||
        task.title.toLowerCase().includes(needle) ||
        taskLabel(task.id).toLowerCase().includes(needle),
    );

  const byColumn = (column: Column) =>
    shown
      .filter((task) => columnOf(task) === column)
      .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
  const repoName = new Map(
    (repositories.data?.repositories ?? []).map((repository) => [repository.id, repository.name]),
  );
  const changeOf = new Map(openChanges.map((change) => [change.task_id, change]));

  return (
    <div className="flex min-h-full flex-col lg:flex-row">
      <div className={`${PAGE} min-w-0 flex-1`}>
        <div className="flex flex-wrap items-center gap-2">
          {TASK_FILTERS.map((value) => (
            <Link
              key={value}
              from="/tasks"
              search={(prev) => ({ ...prev, status: value === "all" ? undefined : value })}
              aria-current={filter === value ? "true" : undefined}
              className={filter === value ? PILL_ON : PILL}
            >
              {FILTER_LABEL[value]}
            </Link>
          ))}
          <span className="flex-1" />
          <label className="flex items-center">
            <span className="sr-only">Search tasks</span>
            <input
              type="search"
              placeholder="Title or ID"
              value={q}
              onChange={(event) =>
                void navigate({
                  search: (prev) => ({ ...prev, q: event.target.value || undefined }),
                  replace: true,
                })
              }
              className="box-border h-9 w-56 rounded-full border border-border bg-surface px-3.5 font-[inherit] text-[13px] text-foreground"
            />
          </label>
          {canCreate && !creating && (
            <button
              type="button"
              onClick={() => setCreating(true)}
              className="min-h-9 cursor-pointer rounded-full border-0 bg-primary px-3.5 font-[inherit] text-[13px] font-semibold text-white"
            >
              New task
            </button>
          )}
        </div>

        {projectId === null ? (
          <p className="m-0 text-sm text-muted-foreground">
            Pick or create a project in the switcher to see its tasks.
          </p>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fit,minmax(230px,1fr))] items-start gap-3.5">
            {COLUMNS.map((column) => {
              const list = byColumn(column.id);
              const cards = column.id === "done" ? list.slice(0, DONE_SHOWN) : list;
              return (
                <section
                  key={column.id}
                  aria-label={column.title}
                  className="flex flex-col gap-2.5 rounded-2xl bg-surface-2 p-3"
                >
                  <h2 className="m-0 px-1 pt-0.5 text-[13px] font-semibold">
                    {column.title} · {list.length}
                  </h2>
                  {cards.length === 0 && (
                    <p className="m-0 px-1 pb-1 text-xs text-muted-foreground">Nothing here.</p>
                  )}
                  {cards.map((task) => (
                    <TaskCard
                      key={task.id}
                      task={task}
                      repository={repoName.get(task.repository_id)}
                      change={changeOf.get(task.id)}
                      stuck={leaseIsStuck(task.status, task.lease, now)}
                    />
                  ))}
                  {list.length > cards.length && (
                    <Link
                      to="/changes"
                      search={{ status: "integrated" }}
                      className="px-1 text-xs font-semibold"
                    >
                      and {list.length - cards.length} more
                    </Link>
                  )}
                </section>
              );
            })}
          </div>
        )}
      </div>
      {canCreate && creating && (
        // Keyed by project: switching projects starts a new draft.
        <NewTaskPanel key={projectId} onClose={() => setCreating(false)} />
      )}
    </div>
  );
}

function TaskCard({
  task,
  repository,
  change,
  stuck,
}: {
  task: TaskListItem;
  repository: string | undefined;
  change: ChangeResponse | undefined;
  stuck: boolean;
}) {
  const { view } = useAtelier();
  const { agentName } = useWorkspace();
  const holder = task.lease?.holder_id;
  const agent = holder ? view(holder) : undefined;
  const column = columnOf(task);
  return (
    <Link
      to="/tasks/$taskId"
      params={{ taskId: task.id }}
      className={`${CARD} flex items-center gap-2.5 border-0 p-3 text-foreground no-underline hover:text-foreground hover:shadow-[0_4px_14px_rgba(20,22,27,0.08)]`}
    >
      {column === "doing" && agent && (
        <AgentCharacter phase={agent.phase} tint={agent.tint} size={45} />
      )}
      <span className="flex min-w-0 flex-col gap-1.5">
        <span className="text-[13px] font-semibold">{task.title}</span>
        <Detail
          task={task}
          repository={repository}
          change={change}
          stuck={stuck}
          agent={agent ? `${agent.agent.name} · ${agent.label}` : agentName(holder)}
        />
      </span>
    </Link>
  );
}

function Detail({
  task,
  repository,
  change,
  stuck,
  agent,
}: {
  task: TaskListItem;
  repository: string | undefined;
  change: ChangeResponse | undefined;
  stuck: boolean;
  agent: string;
}) {
  const { agentName } = useWorkspace();
  const chip = (text: string, tone: string) => (
    <span
      className={`inline-flex items-center self-start rounded-full px-2 py-[3px] text-[11px] font-semibold ${tone}`}
    >
      {text}
    </span>
  );
  if (task.status === "blocked")
    return chip("Blocked · waits on a dependency", "bg-[#fff4db] text-[#6b4600]");
  if (task.status === "failed") {
    return chip(
      `Failed · ${task.attempts}/${task.max_attempts} attempts`,
      "bg-[#fdecec] text-[#b4232a]",
    );
  }
  if (stuck) return chip(`Lease expired · ${agent}`, "bg-[#fdecec] text-[#b4232a]");
  switch (task.status) {
    case "claimed":
    case "running":
      return <span className="text-xs text-muted-foreground">{agent}</span>;
    case "change_proposed":
      return change ? (
        <span
          className={`text-xs ${change.status === "validated" ? "text-[#0a5e56]" : "text-muted-foreground"}`}
        >
          {change.status === "validated" ? "✓ Checks green" : "Checks running"} · by{" "}
          {agentName(change.proposed_by)}
        </span>
      ) : (
        <span className="text-xs text-muted-foreground">Change proposed</span>
      );
    case "completed":
      return (
        <span className="text-xs text-muted-foreground">
          Integrated{repository && ` · ${repository}`}
        </span>
      );
    default:
      return (
        <span className="text-xs text-muted-foreground">
          {repository ?? taskLabel(task.id)} · ready
          {task.attempts > 0 &&
            ` · ${task.attempts} attempt${task.attempts === 1 ? "" : "s"} so far`}
        </span>
      );
  }
}
