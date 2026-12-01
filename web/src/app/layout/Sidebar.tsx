import { Link, useNavigate } from "@tanstack/react-router";
import {
  Bot,
  Building2,
  Check,
  ChevronsUpDown,
  FolderCog,
  FolderGit2,
  GitPullRequestArrow,
  History,
  KeyRound,
  LayoutGrid,
  ListChecks,
  MailWarning,
  Network,
  Plug,
  Plus,
  Settings,
  SquareTerminal,
  Users,
} from "lucide-react";
import type { ReactNode } from "react";
import { useDeadLetters } from "@/api/queries";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Kbd } from "@/components/ui/kbd";
import { StatusDot } from "@/components/ui/status-dot";
import { initials, ownedBy } from "@/domain/organizations";
import { leaseIsLive, leaseIsStuck } from "@/domain/status";
import { DELIVERY_RETRY, SECRET_SET } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import {
  AGENT_MANAGE,
  CATALOG_MANAGE,
  CODE_READ,
  LOG_READ,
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
    | "/code"
    | "/connections"
    | "/organization"
    | "/members"
    | "/project"
    | "/secrets"
    | "/log"
    | "/dead-letters"
    | "/shell"
    | "/settings";
  label: string;
  icon: ReactNode;
  hint?: ReactNode;
};

/**
 * The console's navigation, in three parts: the work of the project shown,
 * the organization that owns it, and the audit trail. The switcher on top
 * picks the organization, and with it the projects the header offers.
 */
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
  const { agents, can, offers, readsCatalog } = useWorkspace();
  const deadLetters = useDeadLetters(offers(DELIVERY_RETRY));
  const now = useNow(5000);
  const icon = "size-[18px]";
  const when = (allowed: boolean, item: Item): Item[] => (allowed ? [item] : []);
  const count = (value: number | undefined) =>
    value !== undefined && <span className="text-xs text-muted-foreground">{value}</span>;

  const work: Item[] = [
    { to: "/", label: "Overview", icon: <LayoutGrid className={icon} />, hint: <Kbd>G O</Kbd> },
    { to: "/tasks", label: "Tasks", icon: <ListChecks className={icon} />, hint: count(taskCount) },
    {
      to: "/changes",
      label: "Changes",
      icon: <GitPullRequestArrow className={icon} />,
      hint: count(openChanges),
    },
    { to: "/graph", label: "Task graph", icon: <Network className={icon} />, hint: <Kbd>G G</Kbd> },
    ...when(can(CODE_READ), {
      to: "/code",
      label: "Code",
      icon: <FolderGit2 className={icon} />,
      hint: <Kbd>G R</Kbd>,
    }),
  ];
  const organization: Item[] = [
    ...when(readsCatalog, {
      to: "/organization",
      label: "Organization",
      icon: <Building2 className={icon} />,
      hint: <Kbd>G H</Kbd>,
    }),
    ...when(readsCatalog, {
      to: "/members",
      label: "Members & groups",
      icon: <Users className={icon} />,
      hint: <Kbd>G M</Kbd>,
    }),
    ...when(can(CATALOG_MANAGE), {
      to: "/project",
      label: "Project settings",
      icon: <FolderCog className={icon} />,
      hint: <Kbd>G P</Kbd>,
    }),
    // The agent list is the operator's: an agent token reads none of it.
    ...when(can(AGENT_MANAGE), {
      to: "/agents",
      label: "Agents",
      icon: <Bot className={icon} />,
      hint: <Kbd>G A</Kbd>,
    }),
    ...when(can(CATALOG_MANAGE), {
      to: "/connections",
      label: "Connections",
      icon: <Plug className={icon} />,
      hint: <Kbd>G N</Kbd>,
    }),
    ...when(offers(SECRET_SET), {
      to: "/secrets",
      label: "Secrets",
      icon: <KeyRound className={icon} />,
      hint: <Kbd>G K</Kbd>,
    }),
  ];
  const audit: Item[] = [
    ...when(can(LOG_READ), {
      to: "/log",
      label: "Change log",
      icon: <History className={icon} />,
      hint: <Kbd>G L</Kbd>,
    }),
    ...when(offers(DELIVERY_RETRY), {
      to: "/dead-letters",
      label: "Dead letters",
      icon: <MailWarning className={icon} />,
      // Only a count worth a look: none stays quiet.
      hint: deadLetters.data?.dead_letters.length ? (
        <span className="text-xs text-destructive">{deadLetters.data.dead_letters.length}</span>
      ) : (
        <Kbd>G D</Kbd>
      ),
    }),
    ...when(can(SHELL_USE), {
      to: "/shell",
      label: "Shell",
      icon: <SquareTerminal className={icon} />,
      hint: <Kbd>G X</Kbd>,
    }),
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

  const group = (title: string, items: Item[], extra?: ReactNode) =>
    items.length > 0 && (
      <div className="flex flex-col gap-px">
        {collapsed ? (
          <span className="mx-2 my-1.5 h-px bg-border" aria-hidden />
        ) : (
          <span className="px-2 pt-2.5 pb-1 text-[11px] font-semibold text-faint">{title}</span>
        )}
        {items.map(link)}
        {extra}
      </div>
    );

  const agentActivity = !collapsed && agents.length > 0 && (
    <div className="mt-1 ml-2 flex flex-col gap-px border-l border-border pl-1">
      {active.map((agent) => (
        <span
          key={agent.id}
          className="flex min-h-6 items-center gap-2.5 px-2 py-[5px] text-[12px] text-soft"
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
        <span className="flex min-h-6 items-center gap-2.5 px-2 py-[5px] text-[12px] text-soft">
          <StatusDot tone="ready" />
          {idle} idle
        </span>
      )}
    </div>
  );

  return (
    <nav
      aria-label="Primary"
      className={cn(
        "box-border flex flex-col gap-px border-r border-border bg-panel px-2 py-2.5",
        collapsed ? "w-full md:w-[52px] md:flex-none" : "w-full md:w-[232px] md:flex-none",
      )}
    >
      {readsCatalog && <OrganizationSwitcher collapsed={collapsed} />}
      {group("Work", work)}
      {group("Organization", organization, agentActivity)}
      {group("Audit", audit)}
      <span className="flex-1" />
      <div className="mt-2 border-t border-border pt-2">
        {link({ to: "/settings", label: "Settings · token", icon: <Settings className={icon} /> })}
      </div>
    </nav>
  );
}

/** Picks the organization the console shows, or every project. */
function OrganizationSwitcher({ collapsed }: { collapsed: boolean }) {
  const { organizations, organization, setOrganization, allProjects, projects, can } =
    useWorkspace();
  const navigate = useNavigate();
  const sets = can(CATALOG_MANAGE);
  if (organizations.length === 0) {
    if (!sets || collapsed) return null;
    return (
      <Link
        to="/setup"
        className="mb-1 flex min-h-11 items-center gap-2.5 rounded-lg border border-dashed border-border-strong p-2 text-[13px] text-soft no-underline hover:bg-surface-2 hover:text-foreground"
      >
        <Plus className="size-4" aria-hidden />
        Set up an organization
      </Link>
    );
  }
  const name = organization?.name ?? "All projects";
  const badge = (label: string) => (
    <span
      aria-hidden
      className="flex size-7 flex-none items-center justify-center rounded-[7px] bg-primary text-[12px] font-bold text-primary-foreground"
    >
      {label}
    </span>
  );
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={collapsed ? `Organization: ${name}` : undefined}
          title={collapsed ? name : undefined}
          className={cn(
            "mb-1 flex min-h-11 w-full cursor-pointer items-center gap-2.5 rounded-lg border border-border bg-surface p-2 text-left font-[inherit] text-foreground hover:bg-surface-2",
            collapsed && "size-9 min-h-0 justify-center border-0 bg-transparent p-0",
          )}
        >
          {badge(organization ? initials(organization.name) : "∗")}
          {!collapsed && (
            <>
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-[13px] font-semibold">{name}</span>
                <span className="text-[11px] text-muted-foreground">
                  {organization ? "Organization · " : ""}
                  {projects.length} {projects.length === 1 ? "project" : "projects"}
                </span>
              </span>
              <ChevronsUpDown className="size-4 text-muted-foreground" aria-hidden />
            </>
          )}
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-[260px]">
        <DropdownMenuLabel>Organizations</DropdownMenuLabel>
        {organizations.map((candidate) => {
          const owned = allProjects.filter((project) => ownedBy(project, candidate.id)).length;
          return (
            <DropdownMenuItem
              key={candidate.id}
              onSelect={() => {
                setOrganization(candidate.id);
                void navigate({ to: "/organization" });
              }}
            >
              {badge(initials(candidate.name))}
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate">{candidate.name}</span>
                <span className="text-[11px] text-muted-foreground">
                  {owned} {owned === 1 ? "project" : "projects"}
                </span>
              </span>
              {candidate.id === organization?.id && <Check className="size-4" aria-label="shown" />}
            </DropdownMenuItem>
          );
        })}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => setOrganization(null)}>
          <span className="flex-1">All projects</span>
          <span className="text-[11px] text-muted-foreground">{allProjects.length}</span>
          {organization === null && <Check className="size-4" aria-label="shown" />}
        </DropdownMenuItem>
        {sets && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => void navigate({ to: "/setup" })}>
              <Plus className="size-4" aria-hidden />
              <span className="flex-1">New organization…</span>
            </DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
