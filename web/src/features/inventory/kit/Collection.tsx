/**
 * The collection of a kind: a search, a filter by status with what each keeps,
 * and the items, either as cards across the page (the overview) or as a
 * narrow list beside the item open. Every kind lays its items out with these.
 */
import { Plus, Search } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { CARD } from "@/components/ui/layout";
import { matches, STATUS_FILTERS, type StatusFilter } from "@/domain/inventory";
import { cn } from "@/lib/utils";

type Searchable = { name: string; description?: string | null; status?: string };

/** The search and the filter of a collection, and what they let through. */
export function useCollection<T extends Searchable>(items: readonly T[]) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<StatusFilter>("all");
  const shown = items.filter((item) => matches(item, query, filter));
  const counts = Object.fromEntries(
    STATUS_FILTERS.map((option) => [
      option.value,
      items.filter((item) => matches(item, "", option.value)).length,
    ]),
  ) as Record<StatusFilter, number>;
  return { query, setQuery, filter, setFilter, shown, counts };
}

export type CollectionState<T extends Searchable> = ReturnType<typeof useCollection<T>>;

/** The search box, the status filter (when the kind has statuses), and the way to add one. */
export function CollectionToolbar<T extends Searchable>({
  state,
  noun,
  statuses = true,
  onCreate,
  createLabel,
  compact = false,
}: {
  state: CollectionState<T>;
  /** The kind in the plural, lowercase: `skills`. */
  noun: string;
  statuses?: boolean;
  onCreate?: () => void;
  createLabel?: string;
  compact?: boolean;
}) {
  return (
    <div className={cn("flex flex-wrap items-center gap-2", !compact && "justify-between")}>
      <div className={cn("flex flex-wrap items-center gap-2", compact && "w-full")}>
        <div className={cn("relative", compact && "w-full")}>
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            aria-hidden
          />
          <Input
            type="search"
            aria-label={`Search ${noun}`}
            placeholder={`Search ${noun}`}
            className={cn("h-8 pl-8", compact ? "w-full" : "w-64")}
            value={state.query}
            onChange={(event) => state.setQuery(event.target.value)}
          />
        </div>
        {statuses && (
          <fieldset
            aria-label="Status"
            className="m-0 inline-flex rounded-lg border border-border bg-surface p-0.5"
          >
            {STATUS_FILTERS.map((option) => (
              <button
                key={option.value}
                type="button"
                aria-pressed={state.filter === option.value}
                onClick={() => state.setFilter(option.value)}
                className={cn(
                  "inline-flex h-7 cursor-pointer items-center gap-1 rounded-md border-0 bg-transparent px-2.5 font-[inherit] text-xs text-muted-foreground hover:text-foreground",
                  state.filter === option.value &&
                    "bg-surface-2 font-semibold text-foreground shadow-[inset_0_0_0_1px_var(--border)]",
                )}
              >
                {option.label}
                <span className="tabular-nums opacity-70">{state.counts[option.value]}</span>
              </button>
            ))}
          </fieldset>
        )}
      </div>
      {onCreate && !compact && (
        <Button variant="primary" onClick={onCreate}>
          <Plus aria-hidden />
          {createLabel}
        </Button>
      )}
    </div>
  );
}

/** Why a collection shows nothing: not read, empty, or nothing matches. */
export function CollectionEmpty({
  isError,
  loaded,
  total,
  shown,
  noun,
  firstTime,
}: {
  isError: boolean;
  loaded: boolean;
  total: number;
  shown: number;
  noun: string;
  /** What to do when there is none yet. */
  firstTime: ReactNode;
}) {
  if (isError) return <Empty>The {noun} could not be read.</Empty>;
  if (!loaded) return <Empty>Loading {noun}…</Empty>;
  if (total === 0) return <Empty>{firstTime}</Empty>;
  if (shown === 0) return <Empty>Nothing matches.</Empty>;
  return null;
}

/** The overview of a kind: one card per item, across the page. */
export function CardGrid({ children }: { children: ReactNode }) {
  return <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">{children}</div>;
}

/** One item in the overview: its name and badge, what it is for, and a footnote or two. */
export function ItemCard({
  title,
  badge,
  description,
  footer,
  onOpen,
}: {
  title: ReactNode;
  badge?: ReactNode;
  description: string;
  footer?: ReactNode;
  onOpen: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className={`${CARD} group flex cursor-pointer flex-col gap-2 p-4 text-left font-[inherit] text-foreground transition-[border-color,box-shadow] hover:border-border-strong hover:shadow-[0_4px_16px_rgba(20,22,27,0.06)] focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none`}
    >
      <span className="flex items-start justify-between gap-2">
        <span className="min-w-0 truncate text-[14px] font-semibold">{title}</span>
        {badge}
      </span>
      <span className="line-clamp-2 min-h-8 text-xs text-muted-foreground">
        {description || "No description."}
      </span>
      {footer && (
        <span className="flex flex-col gap-0.5 text-[11px] text-muted-foreground">{footer}</span>
      )}
    </button>
  );
}

/** The narrow list beside the item open. */
export function ItemList({ label, children }: { label: string; children: ReactNode }) {
  return (
    <ul aria-label={label} className="m-0 flex list-none flex-col gap-0.5 p-0">
      {children}
    </ul>
  );
}

/** One row of the narrow list. */
export function ItemRow({
  title,
  subtitle,
  badge,
  selected,
  onOpen,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  badge?: ReactNode;
  selected: boolean;
  onOpen: () => void;
}) {
  return (
    <li>
      <button
        type="button"
        aria-current={selected ? "true" : undefined}
        onClick={onOpen}
        className={cn(
          "relative flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border-0 bg-transparent px-2.5 py-2 text-left font-[inherit] text-foreground hover:bg-surface-2",
          selected &&
            "bg-surface-2 before:absolute before:top-2 before:bottom-2 before:left-0 before:w-[3px] before:rounded-full before:bg-primary",
        )}
      >
        <span className="flex min-w-0 flex-col">
          <span className="truncate text-[13px] font-semibold">{title}</span>
          {subtitle && (
            <span className="truncate text-[11px] text-muted-foreground">{subtitle}</span>
          )}
        </span>
        {badge}
      </button>
    </li>
  );
}

/**
 * The open item beside the list: the list keeps its place on the left, so
 * moving from one item to the next is one click.
 */
export function SplitView({ aside, children }: { aside: ReactNode; children: ReactNode }) {
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[16rem_minmax(0,1fr)]">
      <aside className="flex flex-col gap-3 lg:sticky lg:top-3">{aside}</aside>
      <div className="flex min-w-0 flex-col gap-5">{children}</div>
    </div>
  );
}
