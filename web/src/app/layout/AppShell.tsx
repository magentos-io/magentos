import { useNavigate, useRouterState } from "@tanstack/react-router";
import { PanelLeft, Search } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { useLive } from "@/api/live";
import { useChanges, useRepositories, useTasks } from "@/api/queries";
import { Logo } from "@/components/Logo";
import { Indicator } from "@/components/ui/indicator";
import { Kbd } from "@/components/ui/kbd";
import { changeIsOpen } from "@/domain/status";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";
import { CommandPalette } from "./CommandPalette";
import { Sidebar } from "./Sidebar";

const LIVE_LABEL = {
  off: { text: "Live off", color: "#52525b" },
  connecting: { text: "Connecting", color: "#e0b050" },
  live: { text: "Live · SSE", color: "#4cc38a" },
  reconnecting: { text: "Reconnecting", color: "#e0b050" },
  refused: { text: "Live refused", color: "#f07171" },
} as const;

export function AppShell({ children }: { children: ReactNode }) {
  const workspace = useWorkspace();
  const navigate = useNavigate();
  const live = useLive();
  const tasks = useTasks(workspace.projectId);
  const changes = useChanges(workspace.projectId);
  const repositories = useRepositories(workspace.projectId);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [collapsed, setCollapsed] = useState(false);
  const pathname = useRouterState({ select: (state) => state.location.pathname });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      if (event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPaletteOpen((open) => !open);
      } else if (event.key.toLowerCase() === "b") {
        event.preventDefault();
        setCollapsed((value) => !value);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useHotkeys({
    "g o": () => void navigate({ to: "/" }),
    "g t": () => void navigate({ to: "/tasks" }),
    "g c": () => void navigate({ to: "/changes" }),
    "g g": () => void navigate({ to: "/graph" }),
    "g a": () => void navigate({ to: "/agents" }),
    "g r": () => void navigate({ to: "/code" }),
    "g n": () => void navigate({ to: "/connections" }),
    "g p": () => void navigate({ to: "/project" }),
    "g h": () => void navigate({ to: "/organization" }),
    "g m": () => void navigate({ to: "/members" }),
    "g k": () => void navigate({ to: "/secrets" }),
    "g d": () => void navigate({ to: "/dead-letters" }),
    "g l": () => void navigate({ to: "/log" }),
    "g s": () => void navigate({ to: "/settings" }),
    "g x": () => void navigate({ to: "/shell" }),
  });

  const liveLabel = LIVE_LABEL[live.status];
  const repositoryName = repositories.data?.repositories[0]?.name;
  const openChanges = changes.data?.changes.filter(changeIsOpen).length;

  return (
    <div className="flex min-h-screen flex-col bg-background text-[13px] text-foreground">
      <header className="flex min-h-12 flex-wrap items-center gap-3 border-b border-border bg-panel px-4 py-1.5">
        <button
          type="button"
          aria-label={collapsed ? "Expand the sidebar" : "Collapse the sidebar"}
          title="Ctrl B"
          onClick={() => setCollapsed((value) => !value)}
          className="hidden cursor-pointer border-0 bg-transparent p-0 text-faint hover:text-foreground md:inline-flex"
        >
          <PanelLeft className="size-4" aria-hidden />
        </button>
        <Logo />
        <span className="font-semibold">Magentos</span>
        <ProjectPicker />
        {repositoryName && (
          <span className="hidden text-xs text-muted-foreground sm:inline">/ {repositoryName}</span>
        )}
        <button
          type="button"
          onClick={() => setPaletteOpen(true)}
          className="mx-auto flex h-7 min-w-0 flex-[0_1_460px] cursor-pointer items-center gap-2 rounded-[7px] border border-border-strong bg-surface px-2.5 text-left font-[inherit] text-xs text-faint"
        >
          <Search className="size-3.5" aria-hidden />
          <span className="flex-1 truncate">Search tasks, changes, IDs… or run a command</span>
          <Kbd>Ctrl K</Kbd>
        </button>
        <Indicator color="#4cc38a">API {workspace.me.server_version}</Indicator>
        {workspace.can("io.magentos.log.read") && (
          <Indicator color={liveLabel.color}>
            <span title={live.error ?? undefined}>{liveLabel.text}</span>
          </Indicator>
        )}
        <button
          type="button"
          aria-label="Account and settings"
          onClick={() => void navigate({ to: "/settings" })}
          className="size-8 flex-none cursor-pointer rounded-full border border-border-strong bg-surface-2 font-[inherit] text-[11px] font-semibold text-soft"
        >
          {{ operator: "OP", agent: "AG", user: "US", worker: "WK" }[workspace.me.principal.kind]}
        </button>
      </header>

      <div className="flex flex-1 flex-wrap md:flex-nowrap">
        <Sidebar
          collapsed={collapsed}
          pathname={pathname}
          taskCount={tasks.data?.tasks.length}
          openChanges={openChanges}
          tasks={tasks.data?.tasks ?? []}
        />
        <main className={cn("min-w-0 flex-[999_1_560px]")}>{children}</main>
      </div>
      <CommandPalette
        open={paletteOpen}
        onOpenChange={setPaletteOpen}
        tasks={tasks.data?.tasks ?? []}
        changes={changes.data?.changes ?? []}
      />
    </div>
  );
}

function ProjectPicker() {
  const { projects, projectId, setProject, readsCatalog, project } = useWorkspace();
  if (!readsCatalog) {
    return <span className="text-xs text-muted-foreground">agent project</span>;
  }
  if (projects.length <= 1) {
    return <span className="text-xs text-muted-foreground">{project?.name ?? "no project"}</span>;
  }
  return (
    <label className="text-xs text-muted-foreground">
      <span className="sr-only">Project</span>
      <select
        value={projectId ?? ""}
        onChange={(event) => setProject(event.target.value)}
        className="h-7 cursor-pointer rounded-md border border-border-strong bg-surface px-1.5 font-[inherit] text-xs text-soft"
      >
        {projects.map((candidate) => (
          <option key={candidate.id} value={candidate.id}>
            {candidate.name}
          </option>
        ))}
      </select>
    </label>
  );
}
