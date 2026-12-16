import { Link, useNavigate, useRouterState } from "@tanstack/react-router";
import { ChevronRight, Plus, Search } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { AgentPanel } from "@/components/atelier/AgentPanel";
import { AtelierProvider, useAtelier } from "@/components/atelier/AtelierProvider";
import { screens } from "@/domain/navigation";
import { TASK_CREATE } from "@/gen/ops";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useWorkspace } from "@/workspace/context";
import { useNavAccess } from "@/workspace/use-nav-access";
import { CommandPalette } from "./CommandPalette";
import { Sidebar } from "./Sidebar";

export function AppShell({ children }: { children: ReactNode }) {
  return (
    <AtelierProvider>
      <Shell>{children}</Shell>
    </AtelierProvider>
  );
}

function Shell({ children }: { children: ReactNode }) {
  const workspace = useWorkspace();
  const navigate = useNavigate();
  const access = useNavAccess();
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

  useHotkeys({
    "g o": () => void navigate({ to: "/" }),
    "g u": () => void navigate({ to: "/chat" }),
    "g t": () => void navigate({ to: "/tasks" }),
    "g v": () => void navigate({ to: "/reviews" }),
    "g y": () => void navigate({ to: "/capacity" }),
    "g i": () => void navigate({ to: "/insights" }),
    "g e": () => void navigate({ to: "/inventory", search: { kind: "skills", tab: "list" } }),
    "g c": () => void navigate({ to: "/changes" }),
    "g g": () => void navigate({ to: "/graph" }),
    "g a": () => void navigate({ to: "/agents" }),
    "g r": () => void navigate({ to: "/code" }),
    "g n": () => void navigate({ to: "/connections" }),
    "g p": () => void navigate({ to: "/project" }),
    "g h": () => void navigate({ to: "/organization" }),
    "g m": () => void navigate({ to: "/members" }),
    "g z": () => void navigate({ to: "/access", search: { tab: "people" } }),
    "g k": () => void navigate({ to: "/secrets" }),
    "g d": () => void navigate({ to: "/dead-letters" }),
    "g l": () => void navigate({ to: "/log" }),
    "g s": () => void navigate({ to: "/account" }),
    "g x": () => void navigate({ to: "/shell" }),
  });

  // The six screens and Settings title the page; a page of the Settings hub
  // keeps its own heading under a way back to the hub.
  const screen = screens(access).find((leaf) =>
    leaf.to === "/" ? pathname === "/" : pathname === leaf.to || pathname.startsWith(`${leaf.to}/`),
  );
  const title = screen?.label ?? (pathname === "/settings" ? "Settings" : null);

  return (
    <div className="flex min-h-screen flex-wrap bg-background text-[13px] text-foreground">
      <Sidebar pathname={pathname} />
      <main className="box-border flex min-w-0 flex-[999_1_560px] flex-col">
        <header className="flex flex-wrap items-center gap-3 px-[clamp(16px,3vw,40px)] pt-5 pb-2">
          {title ? (
            <h1 className="m-0 flex-[1_1_200px] font-display text-[26px] leading-[1.2] font-bold tracking-[-0.02em]">
              {title}
            </h1>
          ) : (
            <p className="m-0 flex flex-[1_1_200px] items-center gap-1 text-sm">
              <Link to="/settings" className="font-semibold">
                Settings
              </Link>
              <ChevronRight className="size-4 text-faint" aria-hidden />
            </p>
          )}
          <button
            type="button"
            onClick={() => setPaletteOpen(true)}
            className="box-border flex h-11 flex-[0_1_340px] cursor-pointer items-center gap-2 rounded-[10px] border border-border bg-surface px-3 text-left font-[inherit] text-[13px] text-faint"
          >
            <Search className="size-4" aria-hidden />
            <span className="min-w-0 flex-1 truncate">Find a task, an agent, an action…</span>
            <kbd className="rounded-[5px] bg-background px-1.5 py-1 font-[inherit] text-[11px] leading-none font-semibold text-muted-foreground">
              Ctrl K
            </kbd>
          </button>
          {workspace.projectId && workspace.offers(TASK_CREATE) && (
            <Link
              to="/tasks"
              search={{ new: true }}
              className="flex h-11 items-center gap-2 rounded-[10px] bg-ink px-[18px] text-sm font-semibold text-white no-underline hover:text-white"
            >
              <Plus className="size-4" aria-hidden strokeWidth={2.4} />
              New task
            </Link>
          )}
        </header>
        {children}
      </main>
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
