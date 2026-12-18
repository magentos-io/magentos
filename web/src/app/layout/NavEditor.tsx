import { ArrowDown, ArrowUp, Eye, EyeOff, Pin, PinOff } from "lucide-react";
import { ICONS } from "@/app/manifests";
import { useLayoutPrefs } from "@/app/prefs-store";
import { useWorkspaceMap } from "@/app/use-workspace-map";
import { Button } from "@/components/ui/button";
import { SidePanel } from "@/components/ui/dialog";
import {
  arrange,
  BAR_SIZE,
  EMPTY_PREFS,
  move,
  toggleHidden,
  togglePin,
} from "@/domain/layout-prefs";

const KEEP = new Set(["atelier", "account"]);

/** Edit navigation: pin entries to the bottom bar, hide, and reorder, kept in this browser. */
export function NavEditor({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const map = useWorkspaceMap();
  const [prefs, change] = useLayoutPrefs();
  const { bar, sections } = arrange(map, prefs);
  const pinned = new Set(bar.map((entry) => entry.id));

  return (
    <SidePanel
      open={open}
      onOpenChange={onOpenChange}
      title="Edit navigation"
      description={`Pin up to ${BAR_SIZE} entries to the bottom bar on a phone, hide the ones you do not use, and put the rest in your order. Kept in this browser.`}
    >
      <div className="flex flex-col gap-5">
        {sections
          .filter((section) => section.id !== "account")
          .map((section) => (
            <section key={section.id} aria-label={section.title} className="flex flex-col gap-1">
              <h3 className="m-0 px-1 text-[11px] font-semibold tracking-[0.06em] text-faint uppercase">
                {section.title}
              </h3>
              {section.all.map((entry, index) => {
                const Icon = ICONS[entry.id];
                const hidden = prefs.hidden.includes(entry.id);
                const isPinned = pinned.has(entry.id);
                return (
                  <div
                    key={entry.id}
                    className="flex min-h-10 items-center gap-1 rounded-lg px-1 hover:bg-surface-2"
                  >
                    {Icon && <Icon className="mx-1 size-4 flex-none text-soft" aria-hidden />}
                    <span className={hidden ? "flex-1 text-faint line-through" : "flex-1"}>
                      {entry.label}
                    </span>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Move ${entry.label} up`}
                      disabled={index === 0}
                      onClick={() => change((p) => move(p, map, entry.id, -1))}
                    >
                      <ArrowUp aria-hidden />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Move ${entry.label} down`}
                      disabled={index === section.all.length - 1}
                      onClick={() => change((p) => move(p, map, entry.id, 1))}
                    >
                      <ArrowDown aria-hidden />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`${isPinned ? "Unpin" : "Pin"} ${entry.label}`}
                      aria-pressed={isPinned}
                      disabled={!isPinned && pinned.size >= BAR_SIZE}
                      onClick={() => change((p) => togglePin(p, map, entry.id))}
                    >
                      {isPinned ? <PinOff aria-hidden /> : <Pin aria-hidden />}
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`${hidden ? "Show" : "Hide"} ${entry.label}`}
                      aria-pressed={hidden}
                      disabled={KEEP.has(entry.id)}
                      onClick={() => change((p) => toggleHidden(p, entry.id))}
                    >
                      {hidden ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
                    </Button>
                  </div>
                );
              })}
            </section>
          ))}
        <Button variant="outline" onClick={() => change(() => EMPTY_PREFS)}>
          Reset to the default arrangement
        </Button>
      </div>
    </SidePanel>
  );
}
