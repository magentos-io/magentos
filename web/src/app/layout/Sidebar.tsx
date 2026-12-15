import { Link } from "@tanstack/react-router";
import {
  BarChart3,
  Check,
  ChevronDown,
  House,
  Library,
  ListChecks,
  MessageSquare,
  Server,
  Settings,
} from "lucide-react";
import { Popover } from "radix-ui";
import { type ReactNode, useState } from "react";
import { useAlerts } from "@/api/analytics";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { needsYou, weekOf } from "@/domain/atelier";
import { currentScreen, screens } from "@/domain/navigation";
import { initials, ownedBy } from "@/domain/organizations";
import { cn } from "@/lib/utils";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { useNavAccess } from "@/workspace/use-nav-access";
import { CreateDialog, type Creating } from "./CreateDialog";

const ICON = "size-5";
const ICONS: Record<string, ReactNode> = {
  atelier: <House className={ICON} aria-hidden />,
  chat: <MessageSquare className={ICON} aria-hidden />,
  tasks: <ListChecks className={ICON} aria-hidden />,
  reviews: <Check className={ICON} aria-hidden />,
  capacity: <Server className={ICON} aria-hidden />,
  insights: <BarChart3 className={ICON} aria-hidden />,
  inventory: <Library className={ICON} aria-hidden />,
};

const NAV =
  "flex min-h-11 w-full items-center gap-2.5 rounded-[10px] px-3 text-left text-sm no-underline";
const NAV_IDLE = "font-medium text-soft hover:bg-surface-2 hover:text-soft";
const NAV_ON = "bg-accent font-semibold text-accent-foreground hover:text-accent-foreground";

/** The logo of the design: an M on a magenta square. */
export function Brand() {
  return (
    <div className="flex items-center gap-2.5 px-2">
      <svg width="28" height="28" viewBox="0 0 28 28" aria-hidden="true">
        <rect width="28" height="28" rx="8" fill="#d1246e" />
        <path
          d="M7 20V9l7 6 7-6v11"
          stroke="#ffffff"
          strokeWidth="2.6"
          fill="none"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
      <span className="font-display text-[19px] leading-none font-bold tracking-[-0.02em]">
        magentos
      </span>
    </div>
  );
}

/**
 * The console's sidebar: the organization and project shown, the six screens
 * where the work happens with what waits in each, the week's deliveries, and
 * Settings, which keeps every page that is set once.
 */
export function Sidebar({ pathname }: { pathname: string }) {
  const access = useNavAccess();
  const { views, tasks, changes, openChanges, now } = useAtelier();
  const alerts = useAlerts();
  const current = currentScreen(pathname, access);

  const stuck = views.filter((view) => needsYou(view.phase)).length;
  const open = tasks.filter((task) => !["completed", "cancelled"].includes(task.status)).length;
  const firing = alerts.data?.rules.filter((rule) => rule.state.firing).length ?? 0;
  const badges: Record<string, { text: string; tone: string; label: string } | null> = {
    chat: stuck
      ? { text: String(stuck), tone: "bg-primary text-white", label: `${stuck} need you` }
      : null,
    tasks: open
      ? { text: String(open), tone: "bg-surface-2 text-soft", label: `${open} open` }
      : null,
    reviews: openChanges.length
      ? {
          text: String(openChanges.length),
          tone: "bg-surface-2 text-soft",
          label: `${openChanges.length} to review`,
        }
      : null,
    insights: firing
      ? {
          text: String(firing),
          tone: "bg-[#fff4db] text-[#6b4600]",
          label: `${firing} alert${firing === 1 ? "" : "s"} firing`,
        }
      : null,
  };

  const week = weekOf(changes, tasks, now);
  const weekTotal = week.shipped + week.open;

  return (
    <aside className="relative z-[2] box-border flex max-w-full flex-[1_1_220px] flex-col gap-[18px] border-r border-border bg-panel px-3.5 py-5 md:sticky md:top-0 md:h-screen md:max-w-[260px] md:overflow-y-auto">
      <Brand />
      <Switcher />
      <nav aria-label="Main" className="flex flex-col gap-0.5">
        {screens(access).map((screen) => {
          const on = current === screen.id;
          const badge = badges[screen.id];
          return (
            <Link
              key={screen.id}
              to={screen.to}
              aria-current={on ? "page" : undefined}
              className={cn(NAV, on ? NAV_ON : NAV_IDLE)}
            >
              {ICONS[screen.id]}
              <span className="flex-1">{screen.label}</span>
              {badge && (
                <span
                  title={badge.label}
                  className={cn(
                    "rounded-full px-[7px] py-1 text-[11px] leading-none font-bold",
                    badge.tone,
                  )}
                >
                  {badge.text}
                </span>
              )}
            </Link>
          );
        })}
      </nav>
      <div className="mt-auto flex flex-col gap-2.5">
        <section
          aria-label="This week"
          className="flex flex-col gap-2 rounded-xl bg-background p-3"
        >
          <span className="text-xs font-semibold">This week</span>
          <span className="text-xs text-muted-foreground">
            {week.shipped} shipped · {week.open} still open
          </span>
          <div className="h-1.5 rounded-[3px] bg-border">
            <div
              className="h-1.5 rounded-[3px] bg-primary"
              style={{ width: `${weekTotal ? Math.round((week.shipped / weekTotal) * 100) : 0}%` }}
            />
          </div>
        </section>
        <Link
          to="/settings"
          aria-current={current === "settings" ? "page" : undefined}
          className={cn(NAV, current === "settings" ? NAV_ON : NAV_IDLE)}
        >
          <Settings className={ICON} aria-hidden />
          Settings
        </Link>
      </div>
    </aside>
  );
}

const ROW =
  "flex min-h-10 w-full cursor-pointer items-center gap-2.5 rounded-lg border-0 px-2 py-1 text-left font-[inherit] text-[13px] text-foreground";

/** The organization and project shown, and the way to another or a new one. */
function Switcher() {
  const {
    organizations,
    organization,
    setOrganization,
    allProjects,
    projects,
    project,
    setProject,
    readsCatalog,
    can,
  } = useWorkspace();
  const { views, openChanges } = useAtelier();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const [creating, setCreating] = useState<Creating | null>(null);
  const manages = can(CATALOG_MANAGE);

  const orgName = organization?.name ?? (organizations.length ? "All projects" : "Magentos");
  const working = views.some((view) => view.attempt);
  const shown = projects.filter((candidate) =>
    candidate.name.toLowerCase().includes(filter.trim().toLowerCase()),
  );
  const create = (kind: Creating) => {
    setOpen(false);
    setCreating(kind);
  };

  const trigger = (
    <button
      type="button"
      aria-label={`Organization ${orgName}, project ${project?.name ?? "none"}`}
      className="flex min-h-11 w-full cursor-pointer items-center gap-2.5 rounded-[10px] border border-border bg-surface p-2.5 text-left font-[inherit] text-foreground hover:bg-surface-2"
    >
      <span
        aria-hidden
        className="flex size-[26px] flex-none items-center justify-center rounded-[7px] bg-ink font-display text-xs font-bold text-white"
      >
        {organization ? initials(organization.name) : "M"}
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[11px] text-faint">{orgName}</span>
        <span className="truncate text-[13px] font-semibold">{project?.name ?? "No project"}</span>
      </span>
      {readsCatalog && <ChevronDown className="size-4 text-faint" aria-hidden />}
    </button>
  );

  // An agent sees its own project only: nothing to switch to.
  if (!readsCatalog) return <div className="pointer-events-none">{trigger}</div>;

  return (
    <>
      <Popover.Root
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (!next) setFilter("");
        }}
      >
        <Popover.Trigger asChild>{trigger}</Popover.Trigger>
        <Popover.Portal>
          <Popover.Content
            align="start"
            sideOffset={6}
            aria-label="Switch organization or project"
            className="z-50 box-border flex w-[300px] max-w-[calc(100vw-32px)] flex-col gap-1 rounded-[14px] border border-border bg-popover p-2 text-foreground shadow-[0_16px_40px_rgba(20,22,27,0.16)]"
          >
            <input
              aria-label="Filter projects"
              placeholder="Go to a project…"
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
              className="mb-1 box-border h-10 rounded-lg border border-border bg-surface px-2.5 font-[inherit] text-[13px] text-foreground"
            />
            {organizations.length > 0 && (
              <>
                <span className="px-2 pt-1.5 pb-0.5 text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
                  Organizations
                </span>
                {organizations.map((candidate) => {
                  const on = candidate.id === organization?.id;
                  const count = allProjects.filter((one) => ownedBy(one, candidate.id)).length;
                  return (
                    <button
                      key={candidate.id}
                      type="button"
                      onClick={() => setOrganization(candidate.id)}
                      className={cn(
                        ROW,
                        on ? "bg-accent font-semibold" : "bg-transparent hover:bg-surface-2",
                      )}
                    >
                      <span
                        aria-hidden
                        className="flex size-[22px] flex-none items-center justify-center rounded-md bg-ink font-display text-[11px] font-bold text-white"
                      >
                        {initials(candidate.name)}
                      </span>
                      <span className="flex-1 truncate">{candidate.name}</span>
                      {on ? (
                        <Check className="size-4" aria-label="shown" />
                      ) : (
                        <span className="text-xs text-muted-foreground">
                          {count} project{count === 1 ? "" : "s"}
                        </span>
                      )}
                    </button>
                  );
                })}
              </>
            )}
            <span className="px-2 pt-2 pb-0.5 text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
              Projects{organization ? ` of ${organization.name}` : ""}
            </span>
            {shown.length === 0 && (
              <span className="px-2 py-2 text-xs text-muted-foreground">
                {projects.length ? "No project matches." : "No project yet."}
              </span>
            )}
            {shown.map((candidate) => {
              const on = candidate.id === project?.id;
              return (
                <button
                  key={candidate.id}
                  type="button"
                  onClick={() => {
                    setProject(candidate.id);
                    setOpen(false);
                  }}
                  className={cn(
                    ROW,
                    on ? "bg-accent font-semibold" : "bg-transparent hover:bg-surface-2",
                  )}
                >
                  <span
                    aria-hidden
                    className="size-2 flex-none rounded-full"
                    style={{ background: on && working ? "#0e8a7e" : "#c9ccd4" }}
                  />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate">{candidate.name}</span>
                    {on && (
                      <span className="text-[11px] font-normal text-muted-foreground">
                        {views.length} agent{views.length === 1 ? "" : "s"} · {openChanges.length}{" "}
                        to review
                      </span>
                    )}
                  </span>
                  {on && <Check className="size-4" aria-label="shown" />}
                </button>
              );
            })}
            {manages && (
              <>
                <div className="my-1 h-px bg-border" />
                {organization && (
                  <button
                    type="button"
                    onClick={() => create("project")}
                    className={cn(
                      ROW,
                      "bg-transparent font-semibold text-accent-foreground hover:bg-surface-2",
                    )}
                  >
                    + New project
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => create("organization")}
                  className={cn(ROW, "bg-transparent text-soft hover:bg-surface-2")}
                >
                  + New organization
                </button>
              </>
            )}
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>
      {creating && <CreateDialog kind={creating} onClose={() => setCreating(null)} />}
    </>
  );
}
