import { Link } from "@tanstack/react-router";
import {
  Activity,
  Bot,
  FolderGit2,
  GitPullRequestArrow,
  History,
  LayoutGrid,
  ListChecks,
  Network,
  Plug,
  Settings,
  SquareTerminal,
} from "lucide-react";
import type { ReactNode } from "react";
import { Kbd } from "@/components/ui/kbd";
import { StatusDot } from "@/components/ui/status-dot";
import { leaseIsLive, leaseIsStuck } from "@/domain/status";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import {
  AGENT_MANAGE,
  ATTEMPT_WATCH,
  CATALOG_MANAGE,
  CODE_READ,
  SHELL_USE,
} from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

type Item = {
  to:
    | "/"
    | "/tasks"
    | "/changes"
    | "/graph"
    | "/agents"
    | "/runners"
    | "/code"
    | "/connections"
    | "/log"
    | "/shell"
    | "/settings";
  label: string;
  icon: ReactNode;
  hint?: ReactNode;
};

export function Sidebar({
  collapsed,
  pathname,
  taskCount,
  openChanges,
  tasks,
}: {
  collapsed: boolean;
  pathname: string;
  taskCount?: number;
  openChanges?: number;
  tasks: TaskListItem[];
}) {
  const { agents, can } = useWorkspace();
  const now = useNow(5000);
  const icon = "size-[18px]";
  const work: Item[] = [
    { to: "/", label: "Overview", icon: <LayoutGrid className={icon} />, hint: <Kbd>G O</Kbd> },
    {
      to: "/tasks",
      label: "Tasks",
      icon: <ListChecks className={icon} />,
      hint: taskCount !== undefined && (
        <span className="text-xs text-muted-foreground">{taskCount}</span>
      ),
    },
    {
      to: "/changes",
      label: "Changes",
      icon: <GitPullRequestArrow className={icon} />,
      hint: openChanges !== undefined && (
        <span className="text-xs text-muted-foreground">{openChanges}</span>
      ),
    },
    { to: "/graph", label: "Task graph", icon: <Network className={icon} />, hint: <Kbd>G G</Kbd> },
    ...(can(ATTEMPT_WATCH)
      ? [{ to: "/runners" as const, label: "Runners", icon: <Activity className={icon} /> }]
      : []),
    // The agent list is the operator's: an agent token reads none of it.
    ...(can(AGENT_MANAGE)
      ? [
          {
            to: "/agents" as const,
            label: "Agents",
            icon: <Bot className={icon} />,
            hint: <Kbd>G A</Kbd>,
          },
        ]
      : []),
  ];
  const govern: Item[] = [
    ...(can(CODE_READ)
      ? [
          {
            to: "/code" as const,
            label: "Code",
            icon: <FolderGit2 className={icon} />,
            hint: <Kbd>G R</Kbd>,
          },
        ]
      : []),
    ...(can(CATALOG_MANAGE)
      ? [
          {
            to: "/connections" as const,
            label: "Connections",
            icon: <Plug className={icon} />,
            hint: <Kbd>G N</Kbd>,
          },
        ]
      : []),
    ...(can("io.magentos.log.read")
      ? [
          {
            to: "/log" as const,
            label: "Change log",
            icon: <History className={icon} />,
            hint: <Kbd>G L</Kbd>,
          },
        ]
      : []),
    ...(can(SHELL_USE)
      ? [
          {
            to: "/shell" as const,
            label: "Shell",
            icon: <SquareTerminal className={icon} />,
            hint: <Kbd>G X</Kbd>,
          },
        ]
      : []),
    { to: "/settings", label: "Settings · token", icon: <Settings className={icon} /> },
  ];

  // Who holds what right now, from the task list's leases.
  const holding = new Map<string, "live" | "stuck">();
  for (const task of tasks) {
    if (!task.lease) continue;
    if (leaseIsLive(task.status, task.lease, now)) holding.set(task.lease.holder_id, "live");
    else if (leaseIsStuck(task.status, task.lease, now) && !holding.has(task.lease.holder_id)) {
      holding.set(task.lease.holder_id, "stuck");
    }
  }
  const active = agents.filter((agent) => holding.has(agent.id) && !agent.disabled_at);
  const idle = agents.filter((agent) => !holding.has(agent.id) && !agent.disabled_at).length;

  const link = (item: Item) => {
    const current = item.to === "/" ? pathname === "/" : pathname.startsWith(item.to);
    return (
      <Link
        key={item.to}
        to={item.to}
        aria-current={current ? "page" : undefined}
        aria-label={collapsed ? item.label : undefined}
        title={collapsed ? item.label : undefined}
        className={cn(
          "flex min-h-6 items-center gap-2.5 rounded-md px-2 py-[5px] text-[13px] text-soft hover:bg-[#18181b] hover:text-soft",
          current && "bg-surface-2 text-foreground hover:text-foreground",
          collapsed && "size-9 justify-center p-0",
        )}
      >
        <span
          className={cn(
            "text-muted-foreground",
            current && "text-foreground",
            !collapsed && "hidden",
          )}
        >
          {item.icon}
        </span>
        {!collapsed && (
          <>
            {item.label}
            <span className="ml-auto">{item.hint}</span>
          </>
        )}
      </Link>
    );
  };

  return (
    <nav
      aria-label="Primary"
      className={cn(
        "box-border flex flex-col gap-px border-r border-border bg-panel px-2 py-2.5",
        collapsed ? "w-full md:w-[52px] md:flex-none" : "w-full md:w-[216px] md:flex-none",
      )}
    >
      {work.map(link)}
      {!collapsed && agents.length > 0 && (
        <>
          <span className="px-2 pt-2.5 pb-1 text-[11px] font-semibold text-faint">Agents</span>
          {active.map((agent) => (
            <span
              key={agent.id}
              className="flex min-h-6 items-center gap-2.5 px-2 py-[5px] text-[13px] text-soft"
              title={[agent.harness, agent.model].filter(Boolean).join(" · ") || undefined}
            >
              <StatusDot tone={holding.get(agent.id) === "stuck" ? "stale" : "claimed"} />
              <span className="truncate">{agent.name}</span>
              {holding.get(agent.id) === "stuck" && (
                <span className="ml-auto text-xs text-status-stale">late</span>
              )}
            </span>
          ))}
          {idle > 0 && (
            <span className="flex min-h-6 items-center gap-2.5 px-2 py-[5px] text-[13px] text-soft">
              <StatusDot tone="ready" />
              {idle} idle
            </span>
          )}
        </>
      )}
      {!collapsed && (
        <span className="px-2 pt-2.5 pb-1 text-[11px] font-semibold text-faint">Govern</span>
      )}
      {govern.map(link)}
    </nav>
  );
}
