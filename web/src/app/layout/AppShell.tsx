import { Link, useNavigate, useRouterState } from "@tanstack/react-router";
import { ChevronRight, Plus, Search } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { Inbox } from "@/app/attention/Inbox";
import { Notifier } from "@/app/attention/Notifier";
import { useWorkspaceMap } from "@/app/use-workspace-map";
import { WIDGETS } from "@/app/widgets";
import { AgentPanel } from "@/components/atelier/AgentPanel";
import { AtelierProvider, useAtelier } from "@/components/atelier/AtelierProvider";
import { SlotsProvider } from "@/components/slots";
import { Button } from "@/components/ui/button";
import { locateRoute, type MapPage, widgetsIn } from "@/domain/workspace-map";
import { TASK_CREATE } from "@/gen/ops";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useWorkspace } from "@/workspace/context";
import { BottomBar } from "./BottomBar";
import { CommandPalette } from "./CommandPalette";
import { Sidebar } from "./Sidebar";

export function AppShell({ children }: { children: ReactNode }) {
  const { can, readsCatalog } = useWorkspace();
  // What the caller may see of the widgets features offer to one another's pages.
  const widgets = useMemo(
    () =>
      WIDGETS.filter(
        (widget) => widgetsIn(widget.slot, [widget], { can, readsCatalog }).length > 0,
      ),
    [can, readsCatalog],
  );
  return (
    <SlotsProvider widgets={widgets}>
      <AtelierProvider>
        <Shell>{children}</Shell>
      </AtelierProvider>
    </SlotsProvider>
  );
}

function Shell({ children }: { children: ReactNode }) {
  const workspace = useWorkspace();
  const navigate = useNavigate();
  const map = useWorkspaceMap();
  const { tasks, changes } = useAtelier();
  const [paletteOpen, setPaletteOpen] = useState(false);
  const pathname = useRouterState({ select: (state) => state.location.pathname });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPaletteOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // One `g x` shortcut per page the caller may open, from the manifests.
  useHotkeys(
    Object.fromEntries(
      map.pages.flatMap((page) =>
        page.keys
          ? [
              [
                page.keys.toLowerCase(),
                () => void navigate({ to: page.to as never, search: page.search as never }),
              ],
            ]
          : [],
      ),
    ),
  );

  const place = locateRoute(pathname, map);
  // A screen titles its own page; a task's page, deeper, shows the way back
  // to its screen; a page of a section keeps its own heading under its place.
  const screen = place?.section.id === "screens" ? place.entry : null;
  const deeper = screen !== null && place?.rest !== "" && screen.tabs.length === 0;

  return (
    // A fixed frame: the page never scrolls, so nothing reflows while it does.
    // The sidebar and the main column scroll on their own, and contain their
    // overscroll so a flick at the end of one does not drag the other.
    <div className="flex h-dvh flex-col overflow-hidden bg-background text-[13px] text-foreground [overflow-x:clip] md:flex-row">
      <Sidebar pathname={pathname} />
      <main
        id="main-scroll"
        className="box-border flex min-h-0 min-w-0 flex-1 flex-col overflow-x-hidden overflow-y-auto overscroll-contain [scrollbar-gutter:stable]"
      >
        <header className="flex flex-wrap items-center gap-3 px-[clamp(16px,3vw,40px)] pt-5 pb-2">
          {screen && !deeper ? (
            <h1 className="m-0 flex-[1_1_200px] font-display text-[26px] leading-[1.2] font-bold tracking-[-0.02em]">
              {screen.label}
            </h1>
          ) : (
            <p className="m-0 flex flex-[1_1_200px] items-center gap-1 text-sm text-muted-foreground">
              {screen ? (
                <Link to={(screen.pages[0]?.to ?? "/") as never} className="font-semibold">
                  {screen.label}
                </Link>
              ) : place && place.section.id !== "account" ? (
                <>
                  <span>{place.section.title}</span>
                  <ChevronRight className="size-4 text-faint" aria-hidden />
                  <span className="font-semibold text-foreground">{place.entry.label}</span>
                </>
              ) : null}
              {deeper && <ChevronRight className="size-4 text-faint" aria-hidden />}
            </p>
          )}
          <button
            type="button"
            onClick={() => setPaletteOpen(true)}
            className="box-border flex h-11 flex-[0_1_340px] cursor-pointer items-center gap-2 rounded-[10px] border border-border bg-surface px-3 text-left font-[inherit] text-[13px] text-faint transition-colors hover:border-border-strong hover:text-muted-foreground"
          >
            <Search className="size-4" aria-hidden />
            <span className="min-w-0 flex-1 truncate">Find a task, an agent, an action…</span>
            <kbd className="rounded-[5px] bg-background px-1.5 py-1 font-[inherit] text-[11px] leading-none font-semibold text-muted-foreground">
              Ctrl K
            </kbd>
          </button>
          <Inbox />
          {workspace.projectId && workspace.offers(TASK_CREATE) && (
            // The task board's own action; elsewhere the page has its own.
            <Button asChild variant={pathname === "/tasks" ? "primary" : "outline"} size="lg">
              <Link to="/tasks" search={{ new: true }}>
                <Plus aria-hidden strokeWidth={2.4} />
                New task
              </Link>
            </Button>
          )}
        </header>
        {place && place.entry.tabs.length > 0 && (
          <EntryTabs tabs={place.entry.tabs} current={place.page} />
        )}
        {children}
      </main>
      <Notifier />
      <BottomBar pathname={pathname} />
      <CommandPalette
        open={paletteOpen}
        onOpenChange={setPaletteOpen}
        tasks={tasks}
        changes={changes}
      />
      <AgentPanel />
    </div>
  );
}

/** The pages of one sidebar entry, as tabs under the header. */
function EntryTabs({ tabs, current }: { tabs: MapPage[]; current?: MapPage }) {
  return (
    <nav
      aria-label="Pages of this section"
      className="flex flex-wrap gap-5 border-b border-border px-[clamp(16px,3vw,40px)]"
    >
      {tabs.map((tab) => {
        const on = tab.path === current?.path;
        return (
          <Link
            key={tab.path}
            to={tab.to as never}
            search={tab.search as never}
            aria-current={on ? "page" : undefined}
            className={
              on
                ? "-mb-px inline-flex h-10 items-center border-b-2 border-primary text-[13px] font-semibold text-foreground no-underline hover:text-foreground"
                : "-mb-px inline-flex h-10 items-center border-b-2 border-transparent text-[13px] text-muted-foreground no-underline transition-colors hover:border-border-strong hover:text-foreground"
            }
          >
            {tab.tabLabel}
          </Link>
        );
      })}
    </nav>
  );
}
