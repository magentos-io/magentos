import { Link } from "@tanstack/react-router";
import { Menu } from "lucide-react";
import { useState } from "react";
import { ICONS } from "@/app/manifests";
import { useLayoutPrefs } from "@/app/prefs-store";
import { useWorkspaceMap } from "@/app/use-workspace-map";
import { SidePanel } from "@/components/ui/dialog";
import { arrange } from "@/domain/layout-prefs";
import { locateRoute } from "@/domain/workspace-map";
import { cn } from "@/lib/utils";
import { NavContent } from "./Sidebar";

const ITEM =
  "flex min-h-14 min-w-0 flex-1 cursor-pointer flex-col items-center justify-center gap-0.5 border-0 bg-transparent px-1 font-[inherit] text-[11px] no-underline";

/**
 * The phone's navigation: the entries the person pinned, and More, which opens
 * the whole sidebar. A row of the frame, so it never moves while the page
 * scrolls; below `md` only (the sidebar serves wider screens).
 */
export function BottomBar({ pathname }: { pathname: string }) {
  const map = useWorkspaceMap();
  const [prefs] = useLayoutPrefs();
  const [more, setMore] = useState(false);
  const { bar } = arrange(map, prefs);
  const current = locateRoute(pathname, map)?.entry.id;
  // The page shown stays reachable from the bar even when it is not pinned.
  const inBar = bar.some((entry) => entry.id === current);

  return (
    <>
      <nav
        aria-label="Main"
        className="flex flex-none items-stretch border-t border-border bg-panel pb-[env(safe-area-inset-bottom)] md:hidden"
      >
        {bar.map((entry) => {
          const Icon = ICONS[entry.id];
          const on = entry.id === current;
          return (
            <Link
              key={entry.id}
              to={(entry.pages[0]?.to ?? "/") as never}
              search={entry.pages[0]?.search as never}
              aria-current={on ? "page" : undefined}
              className={cn(ITEM, on ? "font-semibold text-primary" : "text-soft")}
            >
              {Icon && <Icon className="size-5" aria-hidden />}
              <span className="max-w-full truncate">{entry.label}</span>
            </Link>
          );
        })}
        <button
          type="button"
          onClick={() => setMore(true)}
          aria-haspopup="dialog"
          className={cn(ITEM, current && !inBar ? "font-semibold text-primary" : "text-soft")}
        >
          <Menu className="size-5" aria-hidden />
          <span>More</span>
        </button>
      </nav>
      <SidePanel open={more} onOpenChange={setMore} title="Menu">
        {/* A tap on a link goes there, and the sheet gets out of the way. */}
        {/* biome-ignore lint/a11y/useKeyWithClickEvents: the click only closes the sheet after a link inside was followed by its own key or tap */}
        {/* biome-ignore lint/a11y/noStaticElementInteractions: same */}
        <div
          className="flex flex-col gap-[18px]"
          onClick={(event) => {
            if ((event.target as HTMLElement).closest("a")) setMore(false);
          }}
        >
          <NavContent pathname={pathname} />
        </div>
      </SidePanel>
    </>
  );
}
