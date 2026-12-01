import { useNavigate } from "@tanstack/react-router";
import { Command } from "cmdk";
import { Dialog as DialogPrimitive } from "radix-ui";
import { signOut } from "@/api/sign-in";
import { StatusDot } from "@/components/ui/status-dot";
import { changeLabel, taskLabel } from "@/domain/format";
import { changeStatusLabel, changeTone, taskStatusLabel, taskTone } from "@/domain/status";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import { TASK_CREATE } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import { AGENT_MANAGE, CATALOG_MANAGE, SHELL_USE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const PAGES = [
  { to: "/", label: "Overview", keys: "G O" },
  { to: "/tasks", label: "Tasks", keys: "G T" },
  { to: "/changes", label: "Changes", keys: "G C" },
  { to: "/graph", label: "Task graph", keys: "G G" },
  { to: "/agents", label: "Agents", keys: "G A" },
  { to: "/code", label: "Code", keys: "G R" },
  { to: "/connections", label: "Connections", keys: "G N" },
  { to: "/organization", label: "Organization", keys: "G H" },
  { to: "/members", label: "Members & groups", keys: "G M" },
  { to: "/project", label: "Project settings", keys: "G P" },
  { to: "/secrets", label: "Secrets", keys: "G K" },
  { to: "/log", label: "Change log", keys: "G L" },
  { to: "/dead-letters", label: "Dead letters", keys: "G D" },
  { to: "/settings", label: "Settings", keys: "G S" },
] as const;
const SHELL_PAGE = { to: "/shell", label: "Shell", keys: "G X" } as const;
const SETUP_PAGE = { to: "/setup", label: "Set up an organization", keys: "" } as const;

const item =
  "flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-[13px] text-soft data-[selected=true]:bg-surface-2 data-[selected=true]:text-foreground";
const group =
  "px-1 py-1 [&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1 [&_[cmdk-group-heading]]:text-[11px] [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-faint";

/** Ctrl K: jump to a page, a task, or a change, or sign out. */
export function CommandPalette({
  open,
  onOpenChange,
  tasks,
  changes,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  tasks: TaskListItem[];
  changes: ChangeResponse[];
}) {
  const navigate = useNavigate();
  const { can, offers, projectId } = useWorkspace();
  const pages = [
    ...PAGES,
    ...(can(SHELL_USE) ? [SHELL_PAGE] : []),
    ...(can(CATALOG_MANAGE) ? [SETUP_PAGE] : []),
  ];
  const go = (action: () => void) => {
    onOpenChange(false);
    action();
  };

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/60" />
        <DialogPrimitive.Content className="fixed top-[12vh] left-1/2 z-50 w-[calc(100%-32px)] max-w-[560px] -translate-x-1/2 overflow-hidden rounded-xl border border-border-strong bg-popover shadow-[0_18px_50px_#000000aa]">
          <DialogPrimitive.Title className="sr-only">Command palette</DialogPrimitive.Title>
          <Command label="Command palette" loop>
            <Command.Input
              autoFocus
              placeholder="Type a page, a task ID or title, a change…"
              className="h-11 w-full border-0 border-b border-border bg-transparent px-3.5 font-[inherit] text-[13px] text-foreground outline-none placeholder:text-faint"
            />
            <Command.List className="max-h-[360px] overflow-y-auto p-1">
              <Command.Empty className="px-3 py-6 text-center text-xs text-muted-foreground">
                Nothing matches.
              </Command.Empty>
              <Command.Group heading="Go to" className={group}>
                {pages.map((page) => (
                  <Command.Item
                    key={page.to}
                    value={`page ${page.label}`}
                    className={item}
                    onSelect={() => go(() => void navigate({ to: page.to }))}
                  >
                    {page.label}
                    <span className="ml-auto font-mono text-[11px] text-faint">{page.keys}</span>
                  </Command.Item>
                ))}
                {projectId && offers(TASK_CREATE) && (
                  <Command.Item
                    value="new task create from an issue"
                    className={item}
                    onSelect={() =>
                      go(() => void navigate({ to: "/tasks", search: { new: true } }))
                    }
                  >
                    New task…
                  </Command.Item>
                )}
                {projectId && can(AGENT_MANAGE) && (
                  <Command.Item
                    value="enroll agent new token"
                    className={item}
                    onSelect={() =>
                      go(() => void navigate({ to: "/agents", search: { enroll: true } }))
                    }
                  >
                    Enroll agent…
                  </Command.Item>
                )}
              </Command.Group>
              {tasks.length > 0 && (
                <Command.Group heading="Tasks" className={group}>
                  {tasks.map((task) => (
                    <Command.Item
                      key={task.id}
                      value={`task ${taskLabel(task.id)} ${task.id} ${task.title}`}
                      className={item}
                      onSelect={() =>
                        go(
                          () =>
                            void navigate({ to: "/tasks/$taskId", params: { taskId: task.id } }),
                        )
                      }
                    >
                      <StatusDot tone={taskTone(task)} />
                      <span className="font-mono text-xs text-faint">{taskLabel(task.id)}</span>
                      <span className="truncate">{task.title}</span>
                      <span className="ml-auto text-[11px] text-faint">
                        {taskStatusLabel(task.status)}
                      </span>
                    </Command.Item>
                  ))}
                </Command.Group>
              )}
              {changes.length > 0 && (
                <Command.Group heading="Changes" className={group}>
                  {changes.map((change) => (
                    <Command.Item
                      key={change.id}
                      value={`change ${changeLabel(change.id)} ${change.id} ${change.branch}`}
                      className={item}
                      onSelect={() =>
                        go(() => void navigate({ to: "/changes", search: { change: change.id } }))
                      }
                    >
                      <StatusDot tone={changeTone(change.status)} />
                      <span className="font-mono text-xs text-faint">{changeLabel(change.id)}</span>
                      <span className="truncate font-mono text-xs">{change.branch}</span>
                      <span className="ml-auto text-[11px] text-faint">
                        {changeStatusLabel(change.status)}
                      </span>
                    </Command.Item>
                  ))}
                </Command.Group>
              )}
              <Command.Group heading="Session" className={group}>
                <Command.Item
                  value="sign out"
                  className={item}
                  onSelect={() => go(() => void signOut())}
                >
                  Sign out
                </Command.Item>
              </Command.Group>
            </Command.List>
          </Command>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
