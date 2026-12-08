import { Link, useNavigate } from "@tanstack/react-router";
import {
  Bot,
  Building2,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsUpDown,
  FolderCog,
  FolderGit2,
  GitPullRequestArrow,
  History,
  KeyRound,
  LayoutGrid,
  ListChecks,
  MailWarning,
  Plug,
  Plus,
  Settings,
  SquareTerminal,
  Users,
} from "lucide-react";
import { type ReactNode, useCallback, useState } from "react";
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
import {
  currentEntry,
  isOpen,
  type NavFolding,
  type NavItem,
  type NavLeaf,
  type NavSection,
  navigation,
  readFolding,
  writeFolding,
} from "@/domain/navigation";
import { initials, ownedBy } from "@/domain/organizations";
import { leaseIsLive, leaseIsStuck } from "@/domain/status";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { useNavAccess } from "./use-nav-access";

const ICON = "size-[18px]";
const ICONS: Record<string, ReactNode> = {
  overview: <LayoutGrid className={ICON} />,
  tasks: <ListChecks className={ICON} />,
  changes: <GitPullRequestArrow className={ICON} />,
  code: <FolderGit2 className={ICON} />,
  "project-settings": <FolderCog className={ICON} />,
  "organization-overview": <Building2 className={ICON} />,
  members: <Users className={ICON} />,
  agents: <Bot className={ICON} />,
  connections: <Plug className={ICON} />,
  secrets: <KeyRound className={ICON} />,
  log: <History className={ICON} />,
  "dead-letters": <MailWarning className={ICON} />,
  shell: <SquareTerminal className={ICON} />,
};

/** The router marks a link `aria-current` by its own rule; this makes that
 * rule the navigation's: the root only on itself, and a page with sections
 * only while the hash names none of them. */
function activeOptions(leaf: NavLeaf, children?: readonly NavLeaf[]) {
  if (leaf.to === "/") return { exact: true };
  if (leaf.hash !== undefined || children?.some((child) => child.hash !== undefined)) {
    return { includeHash: true };
  }
  return undefined;
}

/** The folding the operator chose, kept in the browser. */
function useFolding() {
  const [folding, setFolding] = useState<NavFolding>(() => readFolding(globalThis.localStorage));
  const toggle = useCallback((id: string, open: boolean) => {
    setFolding((current) => {
      const next = { ...current, [id]: open };
      writeFolding(globalThis.localStorage, next);
      return next;
    });
  }, []);
  return { folding, toggle };
}

/**
 * The console's navigation, by scope: the project picked here, the
 * organization picked on top, and the deployment's operations. Each section
 * folds; Tasks and Settings unfold into their views and sections.
 */
export function Sidebar({
  collapsed,
  pathname,
  hash,
  taskCount,
  openChanges,
  tasks,
  repositoryName,
}: {
  collapsed: boolean;
  pathname: string;
  hash: string;
  taskCount?: number;
  openChanges?: number;
  tasks: TaskListItem[];
  repositoryName?: string;
}) {
  const { agents, readsCatalog } = useWorkspace();
  const access = useNavAccess();
  const deadLetters = useDeadLetters(access.retriesDeliveries);
  const now = useNow(5000);
  const { folding, toggle } = useFolding();
  const sections = navigation(access);

  const count = (value: number | undefined) =>
    value !== undefined && <span className="text-xs text-muted-foreground">{value}</span>;
  const dead = deadLetters.data?.dead_letters.length ?? 0;
  // What an entry shows on its right: a count worth a look, else its hotkey.
  const hints: Record<string, ReactNode> = {
    tasks: count(taskCount),
    changes: count(openChanges),
    // Only a count worth a look: none stays quiet.
    "dead-letters": dead > 0 && <span className="text-xs text-destructive">{dead}</span>,
  };
  const hint = (leaf: NavLeaf) => hints[leaf.id] || (leaf.keys && <Kbd>{leaf.keys}</Kbd>);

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
  const agentActivity = agents.length > 0 && (
    <div className="ml-[17px] flex flex-col gap-px border-l border-border pl-1">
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

  const entry = (item: NavItem) => {
    const shown = currentEntry(item, pathname, hash);
    const current = shown === item.id;
    const holds = shown !== null;
    const unfolded = !collapsed && (holds || folding[item.id] === true);
    return (
      <div key={item.id} className="flex flex-col gap-px">
        <div className="group/entry relative flex items-center">
          <Link
            to={item.to}
            activeOptions={activeOptions(item, item.children)}
            aria-current={current ? "page" : undefined}
            aria-label={collapsed ? item.label : undefined}
            title={collapsed ? item.label : undefined}
            className={cn(
              "flex min-h-6 flex-1 items-center gap-2.5 rounded-md px-2 py-[5px] text-[13px] text-soft hover:bg-[#18181b] hover:text-soft",
              current && "bg-surface-2 text-foreground hover:text-foreground",
              holds && !current && "text-foreground hover:text-foreground",
              collapsed && "size-9 flex-none justify-center p-0",
            )}
          >
            <span
              className={cn(
                "text-muted-foreground",
                (current || holds) && "text-foreground",
                !collapsed && "hidden",
              )}
            >
              {ICONS[item.id]}
            </span>
            {!collapsed && (
              <>
                {item.label}
                <span
                  className={cn(
                    "ml-auto",
                    item.children && !holds && "group-hover/entry:invisible",
                  )}
                >
                  {hint(item)}
                </span>
              </>
            )}
          </Link>
          {!collapsed && item.children && !holds && (
            <button
              type="button"
              aria-expanded={unfolded}
              aria-label={`${unfolded ? "Fold" : "Unfold"} ${item.label}`}
              onClick={() => toggle(item.id, !unfolded)}
              className="absolute right-1 flex size-5 cursor-pointer items-center justify-center border-0 bg-transparent p-0 text-faint opacity-0 group-hover/entry:opacity-100 focus-visible:opacity-100"
            >
              {unfolded ? (
                <ChevronDown className="size-3.5" />
              ) : (
                <ChevronRight className="size-3.5" />
              )}
            </button>
          )}
        </div>
        {unfolded && item.children && (
          <div className="ml-[17px] flex flex-col gap-px border-l border-border pl-1">
            {item.children.map((child) => {
              const here = shown === child.id;
              return (
                <Link
                  key={child.id}
                  to={child.to}
                  hash={child.hash}
                  activeOptions={activeOptions(child)}
                  aria-current={here ? "page" : undefined}
                  className={cn(
                    "flex min-h-6 items-center gap-2.5 rounded-md px-2 py-[4px] text-[12.5px] text-soft hover:bg-[#18181b] hover:text-soft",
                    here && "bg-surface-2 text-foreground hover:text-foreground",
                  )}
                >
                  {child.label}
                  <span className="ml-auto">{hint(child)}</span>
                </Link>
              );
            })}
          </div>
        )}
        {!collapsed && item.id === "agents" && agentActivity}
      </div>
    );
  };

  const section = (part: NavSection) => {
    const open = collapsed || isOpen(folding, part.id, true);
    return (
      <div key={part.id} className="flex flex-col gap-px">
        {collapsed ? (
          <span className="mx-2 my-1.5 h-px bg-border" aria-hidden />
        ) : (
          <button
            type="button"
            aria-expanded={open}
            onClick={() => toggle(part.id, !open)}
            className="group/section flex cursor-pointer items-center gap-1 border-0 bg-transparent px-2 pt-2.5 pb-1 text-left font-[inherit] text-[11px] font-semibold text-faint hover:text-soft"
          >
            {part.title}
            <ChevronDown
              aria-hidden
              className={cn(
                "size-3 opacity-0 transition-transform group-hover/section:opacity-100",
                !open && "-rotate-90 opacity-100",
              )}
            />
          </button>
        )}
        {open && part.id === "project" && !collapsed && readsCatalog && (
          <ProjectPicker repositoryName={repositoryName} />
        )}
        {open && part.items.map(entry)}
      </div>
    );
  };

  return (
    <nav
      aria-label="Primary"
      className={cn(
        "box-border flex flex-col gap-px border-r border-border bg-panel px-2 py-2.5",
        collapsed ? "w-full md:w-[52px] md:flex-none" : "w-full md:w-[232px] md:flex-none",
      )}
    >
      {readsCatalog && <OrganizationSwitcher collapsed={collapsed} />}
      {sections.map(section)}
      <span className="flex-1" />
      <div className="mt-2 border-t border-border pt-2">
        <Link
          to="/settings"
          aria-current={pathname.startsWith("/settings") ? "page" : undefined}
          aria-label={collapsed ? "Account and token" : undefined}
          title={collapsed ? "Account and token" : undefined}
          className={cn(
            "flex min-h-6 items-center gap-2.5 rounded-md px-2 py-[5px] text-[13px] text-soft hover:bg-[#18181b] hover:text-soft",
            pathname.startsWith("/settings") && "bg-surface-2 text-foreground",
            collapsed && "size-9 justify-center p-0",
          )}
        >
          <Settings className={cn(ICON, !collapsed && "hidden")} />
          {!collapsed && (
            <>
              Account &amp; token
              <span className="ml-auto">
                <Kbd>G S</Kbd>
              </span>
            </>
          )}
        </Link>
      </div>
    </nav>
  );
}

/** The project the Project section shows, picked among the organization's. */
function ProjectPicker({ repositoryName }: { repositoryName?: string }) {
  const { projects, project, setProject, organization } = useWorkspace();
  const label = (
    <span className="flex min-w-0 flex-1 flex-col">
      <span className="truncate text-[13px] font-medium text-foreground">
        {project?.name ?? "No project yet"}
      </span>
      {repositoryName && (
        <span className="truncate text-[11px] text-muted-foreground">{repositoryName}</span>
      )}
    </span>
  );
  const frame =
    "mb-1 flex min-h-8 w-full items-center gap-2 rounded-md px-2 py-1 text-left font-[inherit]";
  if (!project) {
    return organization ? (
      <Link
        to="/organization"
        className={cn(frame, "text-[13px] text-soft no-underline hover:bg-surface-2")}
      >
        <Plus className="size-4" aria-hidden />
        New project in {organization.name}
      </Link>
    ) : null;
  }
  if (projects.length <= 1) return <div className={frame}>{label}</div>;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={`Project: ${project.name}`}
          className={cn(frame, "cursor-pointer border-0 bg-transparent hover:bg-surface-2")}
        >
          {label}
          <ChevronsUpDown className="size-4 text-muted-foreground" aria-hidden />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-[220px]">
        <DropdownMenuLabel>Projects</DropdownMenuLabel>
        {projects.map((candidate) => (
          <DropdownMenuItem key={candidate.id} onSelect={() => setProject(candidate.id)}>
            <span className="flex-1 truncate">{candidate.name}</span>
            {candidate.id === project.id && <Check className="size-4" aria-label="shown" />}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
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
