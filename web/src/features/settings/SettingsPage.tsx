/**
 * Settings: every page that is set once rather than worked in, by theme. The
 * groups come from the navigation, so the hub, the sidebar, and the command
 * palette offer the same pages to the same caller.
 */
import { Link } from "@tanstack/react-router";
import { CARD, H2, PAGE } from "@/components/ui/layout";
import { settingsGroups } from "@/domain/navigation";
import { useNavAccess } from "@/workspace/use-nav-access";

export function SettingsPage() {
  const groups = settingsGroups(useNavAccess());
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">
        What you set once: the project, who has access, the tools Magentos connects to, and the
        pages for when something needs a closer look.
      </p>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(280px,1fr))] gap-3.5">
        {groups.map((group) => (
          <section
            key={group.id}
            aria-labelledby={`settings-${group.id}`}
            className={`${CARD} flex flex-col gap-2 p-[18px]`}
          >
            <h2 id={`settings-${group.id}`} className={H2}>
              {group.title}
            </h2>
            <ul className="m-0 flex list-none flex-col p-0">
              {group.items.map((item) => (
                <li key={item.id}>
                  <Link
                    to={item.to}
                    hash={item.hash}
                    className="flex min-h-10 items-center justify-between gap-3 rounded-lg px-2 text-sm text-foreground no-underline hover:bg-hover hover:text-foreground"
                  >
                    <span>{item.label}</span>
                    {item.keys && (
                      <kbd className="font-mono text-[11px] text-faint">{item.keys}</kbd>
                    )}
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
