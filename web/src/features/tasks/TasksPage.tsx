import { useNavigate, useSearch } from "@tanstack/react-router";
import { useTasks } from "@/api/queries";
import { TaskTable, TaskTableHints } from "@/components/TaskTable";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { taskLabel } from "@/domain/format";
import { TASK_STATUSES, taskStatusLabel } from "@/domain/status";
import { TASK_CREATE } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";
import { NewTaskPanel } from "./NewTaskPanel";

export function TasksPage() {
  const { status = "open", q = "", new: creating = false } = useSearch({ from: "/tasks" });
  const navigate = useNavigate({ from: "/tasks" });
  const { projectId, offers } = useWorkspace();
  const canCreate = projectId !== null && offers(TASK_CREATE);
  const setCreating = (open: boolean) =>
    void navigate({ search: (prev) => ({ ...prev, new: open || undefined }) });
  const tasks = useTasks(projectId);

  const needle = q.trim().toLowerCase();
  const shown = (tasks.data?.tasks ?? [])
    .filter((task) =>
      status === "all"
        ? true
        : status === "open"
          ? !["completed", "cancelled"].includes(task.status)
          : task.status === status,
    )
    .filter(
      (task) =>
        !needle ||
        task.title.toLowerCase().includes(needle) ||
        task.id.includes(needle) ||
        taskLabel(task.id).toLowerCase().includes(needle),
    )
    .reverse();

  return (
    <div className="flex min-h-full flex-col lg:flex-row">
      <div className="flex min-w-0 flex-1 flex-col gap-4 px-[22px] pt-[18px] pb-8">
        <div className="flex flex-wrap items-center gap-2.5">
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Tasks</h1>
          <span className="text-xs text-muted-foreground">
            {tasks.data ? `${tasks.data.tasks.length} in this project` : "loading…"}
            {tasks.data?.truncated && " · showing the oldest 1000"}
          </span>
          <span className="flex-1" />
          <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
            State
            <Select
              value={status}
              onChange={(event) =>
                void navigate({ search: (prev) => ({ ...prev, status: event.target.value }) })
              }
            >
              <option value="open">not finished</option>
              <option value="all">any</option>
              {TASK_STATUSES.map((value) => (
                <option key={value} value={value}>
                  {taskStatusLabel(value)}
                </option>
              ))}
            </Select>
          </label>
          <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <span className="sr-only">Search</span>
            <Input
              type="search"
              placeholder="Title or ID"
              value={q}
              onChange={(event) =>
                void navigate({
                  search: (prev) => ({ ...prev, q: event.target.value || undefined }),
                  replace: true,
                })
              }
              className="w-56"
            />
          </label>
          {canCreate && !creating && (
            <Button variant="primary" onClick={() => setCreating(true)}>
              New task
            </Button>
          )}
        </div>
        <Card>
          <CardHeader>
            <CardTitle>{shown.length} tasks</CardTitle>
            <CardDescription>newest first</CardDescription>
            <span className="flex-1" />
            <TaskTableHints />
          </CardHeader>
          {tasks.isError ? (
            <Empty>Tasks could not be read.</Empty>
          ) : (
            <TaskTable tasks={shown} grouped={false} maxHeight={640} />
          )}
        </Card>
      </div>
      {canCreate && creating && (
        // Keyed by project: switching projects starts a new draft.
        <NewTaskPanel key={projectId} onClose={() => setCreating(false)} />
      )}
    </div>
  );
}
