import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { type ColumnDef, flexRender, getCoreRowModel, useReactTable } from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { RotateCw } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { dismissReconnect, entriesOf, useLive } from "@/api/live";
import { keys, type LogFilters, useLogs } from "@/api/queries";
import { ActorKindBadge, actorLabel } from "@/components/LogEntry";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { Prop } from "@/components/ui/prop";
import { Segmented } from "@/components/ui/segmented";
import { summarizeEntry } from "@/domain/describe";
import { clock, dateTime, shortUuid } from "@/domain/format";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { JsonValue } from "@/gen/serde_json/JsonValue";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { copy } from "@/lib/clipboard";
import { cn } from "@/lib/utils";
import { LOG_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

import type { ActorFilter } from "./search-params";

const TABLES = [
  "tasks",
  "leases",
  "changes",
  "tags",
  "agents",
  "agent_tokens",
  "projects",
  "repositories",
  "connections",
];
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const ROW =
  "grid grid-cols-[60px_64px_170px_100px_56px_110px_minmax(190px,1fr)] items-center gap-2.5";
const OP_COLORS = {
  insert: "var(--status-done)",
  update: "var(--status-claimed)",
  delete: "var(--destructive)",
};

function matches(entry: ChangeLogEntry, filters: LogFilters): boolean {
  if (filters.actor_kind && entry.actor_kind !== filters.actor_kind) return false;
  if (filters.table && entry.table !== filters.table) return false;
  if (filters.resource && !entry.resources.includes(filters.resource)) return false;
  return true;
}

export function LogPage() {
  const search = useSearch({ from: "/log" });
  const navigate = useNavigate({ from: "/log" });
  const { can, agentName } = useWorkspace();
  const live = useLive();
  const [paused, setPaused] = useState<number | null>(null);
  const [resourceDraft, setResourceDraft] = useState(search.resource ?? "");
  const scroller = useRef<HTMLDivElement>(null);

  const filters: LogFilters = useMemo(
    () => ({
      actor_kind: search.actor && search.actor !== "any" ? search.actor : undefined,
      table: search.table || undefined,
      resource: search.resource || undefined,
    }),
    [search.actor, search.table, search.resource],
  );
  const logs = useLogs(filters, can(LOG_READ));
  const loaded = useMemo(() => logs.data?.pages.flatMap((page) => page.entries) ?? [], [logs.data]);

  // Entries the stream brought since the pages were read, newest first.
  // Memoized: the table below recomputes its rows, and queues a state update,
  // whenever `data` changes identity, so a fresh array on every render loops.
  const newest = loaded[0]?.id ?? 0;
  const streamed = useMemo(() => {
    const known = new Set(loaded.map((entry) => entry.id));
    return entriesOf(live.commits).filter(
      (entry) => !known.has(entry.id) && entry.id > newest && matches(entry, filters),
    );
  }, [live.commits, loaded, newest, filters]);
  const shownStream = useMemo(
    () => (paused === null ? streamed : streamed.filter((entry) => entry.id <= paused)),
    [streamed, paused],
  );
  const waiting = streamed.length - shownStream.length;
  const entries = useMemo(() => [...shownStream, ...loaded], [shownStream, loaded]);
  const selected =
    entries.find((entry) => entry.id === search.entry) ??
    (search.entry === undefined ? (entries[0] ?? null) : null);
  const selectedIndex = selected ? entries.indexOf(selected) : -1;

  const update = (next: Partial<typeof search>) =>
    void navigate({ search: (prev) => ({ ...prev, ...next }), replace: true });
  const togglePause = () =>
    setPaused((value) => (value === null ? (streamed[0]?.id ?? newest) : null));

  const columns = useMemo<ColumnDef<ChangeLogEntry>[]>(
    () => [
      {
        id: "id",
        cell: ({ row }) => <span className="font-mono text-faint">{row.original.id}</span>,
      },
      {
        id: "at",
        cell: ({ row }) => (
          <span className="font-mono text-muted-foreground">{clock(row.original.occurred_at)}</span>
        ),
      },
      {
        id: "actor",
        cell: ({ row }) => (
          <span className="inline-flex min-w-0 items-center gap-1.5">
            <ActorKindBadge kind={row.original.actor_kind} />
            <span className="truncate">{actorLabel(row.original, agentName)}</span>
          </span>
        ),
      },
      {
        id: "table",
        cell: ({ row }) => <span className="font-mono text-soft">{row.original.table}</span>,
      },
      {
        id: "op",
        cell: ({ row }) => (
          <span
            className="font-mono text-[11px] uppercase"
            style={{ color: OP_COLORS[row.original.change] }}
          >
            {row.original.change}
          </span>
        ),
      },
      {
        id: "resource",
        cell: ({ row }) => (
          <span className="truncate font-mono text-link" title={row.original.record_key}>
            {shortUuid(row.original.record_key)}
          </span>
        ),
      },
      {
        id: "what",
        cell: ({ row }) => (
          <span className="truncate text-soft">{summarizeEntry(row.original)}</span>
        ),
      },
    ],
    [agentName],
  );
  const table = useReactTable({
    data: entries,
    columns,
    getCoreRowModel: getCoreRowModel(),
    getRowId: (entry) => String(entry.id),
  });
  const rows = table.getRowModel().rows;
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 34,
    overscan: 16,
  });
  const virtualItems = virtualizer.getVirtualItems();
  const lastIndex = virtualItems.at(-1)?.index ?? -1;
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = logs;
  useEffect(() => {
    if (lastIndex >= rows.length - 8 && hasNextPage && !isFetchingNextPage) void fetchNextPage();
  }, [lastIndex, rows.length, hasNextPage, isFetchingNextPage, fetchNextPage]);

  const select = (index: number) => {
    const entry = entries[index];
    if (!entry) return;
    update({ entry: entry.id });
    virtualizer.scrollToIndex(index, { align: "auto" });
  };
  useHotkeys({
    j: () => select(selectedIndex + 1),
    k: () => select(selectedIndex - 1),
    " ": togglePause,
  });

  const exportJsonl = () => {
    const blob = new Blob([entries.map((entry) => JSON.stringify(entry)).join("\n")], {
      type: "application/x-ndjson",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `magentos-change-log-${new Date().toISOString().slice(0, 19)}.jsonl`;
    link.click();
    URL.revokeObjectURL(url);
  };

  if (!can(LOG_READ)) {
    return <Empty className="py-12">The change log is for the operator token only.</Empty>;
  }

  return (
    <div className="flex flex-col gap-3.5 px-[clamp(16px,3vw,40px)] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Change log</h1>
        <span className="text-xs text-muted-foreground">
          every write, with who made it and in which transaction
        </span>
        <span className="flex-1" />
        <Button
          size="lg"
          aria-pressed={paused === null}
          onClick={togglePause}
          className={cn(paused === null && "border-[#1e5a3c] bg-[#e1f3f0] text-[#86efac]")}
        >
          <span
            className={cn(
              "size-[7px] rounded-full",
              paused === null ? "bg-status-done" : "bg-faint",
            )}
          />
          {paused === null ? "Live" : "Paused"} <Kbd>Space</Kbd>
        </Button>
        <Button size="lg" onClick={exportJsonl} disabled={entries.length === 0}>
          Export JSONL
        </Button>
      </div>

      {live.reconnect && (
        <div
          role="status"
          className="flex flex-wrap items-center gap-2.5 rounded-lg border border-[#2b3a63] bg-[#121a2e] px-3.5 py-2.5 text-xs text-[#c9d6f5]"
        >
          <RotateCw className="size-4 text-status-claimed" aria-hidden />
          <span>
            <b className="text-foreground">
              Reconnected after {Math.round(live.reconnect.downForMs / 1000)} s.
            </b>{" "}
            Replayed {live.reconnect.replayed} commits
            {live.reconnect.from && (
              <>
                {" "}
                from position <span className="font-mono">{live.reconnect.from}</span>
              </>
            )}
            ; nothing was missed.
          </span>
          <span className="flex-1" />
          <Button onClick={dismissReconnect}>Dismiss</Button>
        </div>
      )}
      {live.status === "reconnecting" && (
        <div
          role="status"
          className="rounded-lg border border-[#6b5320] bg-[#2a2111] px-3.5 py-2.5 text-xs text-[#f5deb0]"
        >
          The stream dropped; reconnecting. It resumes after the last commit received.
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2.5">
        <Segmented<ActorFilter>
          label="Actor kind"
          value={search.actor ?? "any"}
          onValueChange={(actor) =>
            update({ actor: actor === "any" ? undefined : actor, entry: undefined })
          }
          options={[
            { value: "any", label: "Any actor" },
            { value: "agent", label: "Agent" },
            { value: "operator", label: "Operator" },
            { value: "user", label: "User" },
            { value: "worker", label: "Worker" },
          ]}
        />
        <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
          Table
          <Select
            value={search.table ?? ""}
            onChange={(event) =>
              update({ table: event.target.value || undefined, entry: undefined })
            }
          >
            <option value="">all tables</option>
            {TABLES.map((name) => (
              <option key={name}>{name}</option>
            ))}
          </Select>
        </label>
        <form
          className="flex flex-[1_1_260px] items-center gap-1.5 text-xs text-muted-foreground"
          onSubmit={(event) => {
            event.preventDefault();
            const value = resourceDraft.trim().replace(/^mrn:io\.magentos:[a-z_]+:/, "");
            if (value && !UUID.test(value)) {
              toast.error("A resource is a UUID or an mrn:io.magentos:… name.");
              return;
            }
            update({ resource: value || undefined, entry: undefined });
          }}
        >
          <label htmlFor="log-resource">Resource</label>
          <Input
            id="log-resource"
            value={resourceDraft}
            onChange={(event) => setResourceDraft(event.target.value)}
            placeholder="UUID or mrn:io.magentos:task:…"
            className="min-w-0 flex-1 font-mono"
          />
          {search.resource && (
            <Button
              onClick={() => {
                setResourceDraft("");
                update({ resource: undefined, entry: undefined });
              }}
            >
              Clear
            </Button>
          )}
        </form>
      </div>

      <div className="flex flex-wrap items-start gap-3">
        <Card aria-label="Change log entries" className="min-w-0 flex-[999_1_640px]">
          <CardHeader>
            <CardTitle>Entries</CardTitle>
            <CardDescription>
              newest first{search.resource && " · filed under this resource"}
            </CardDescription>
            <span className="flex-1" />
            {waiting > 0 && (
              <button
                type="button"
                className="cursor-pointer border-0 bg-transparent p-0 text-xs text-status-claimed"
                onClick={() => setPaused(null)}
              >
                {waiting} new · resume
              </button>
            )}
          </CardHeader>
          <div className="overflow-x-auto">
            <div className="min-w-[900px]">
              <div
                className={cn(
                  ROW,
                  "min-h-7 border-b border-row px-3.5 text-[11px] font-semibold text-faint",
                )}
              >
                <span>#</span>
                <span>TIME</span>
                <span>ACTOR</span>
                <span>TABLE</span>
                <span>OP</span>
                <span>RECORD</span>
                <span>WHAT CHANGED</span>
              </div>
              {logs.isError ? (
                <Empty>The change log could not be read.</Empty>
              ) : rows.length === 0 ? (
                <Empty>{logs.isPending ? "Loading…" : "No entry matches."}</Empty>
              ) : (
                <div ref={scroller} className="max-h-[620px] overflow-y-auto">
                  <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
                    {virtualItems.map((virtual) => {
                      const row = rows[virtual.index];
                      if (!row) return null;
                      const isSelected = row.original.id === selected?.id;
                      const isNew = virtual.index < shownStream.length;
                      return (
                        <button
                          key={row.id}
                          type="button"
                          aria-pressed={isSelected}
                          onClick={() => update({ entry: row.original.id })}
                          className={cn(
                            ROW,
                            "absolute inset-x-0 top-0 cursor-pointer border-0 border-b border-row bg-transparent px-3.5 text-left font-[inherit] text-xs whitespace-nowrap text-foreground hover:bg-hover",
                            isNew && "bg-[#12161f]",
                            isSelected &&
                              "bg-selected shadow-[inset_2px_0_0_var(--primary)] hover:bg-selected",
                          )}
                          style={{
                            transform: `translateY(${virtual.start}px)`,
                            height: virtual.size,
                          }}
                        >
                          {row.getVisibleCells().map((cell) => (
                            <span key={cell.id} className="flex min-w-0 items-center">
                              {flexRender(cell.column.columnDef.cell, cell.getContext())}
                            </span>
                          ))}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>
          </div>
          <div className="flex justify-center p-2.5 text-xs text-muted-foreground">
            {logs.isFetchingNextPage
              ? "Loading older…"
              : logs.hasNextPage
                ? "Scroll for older entries"
                : rows.length > 0
                  ? "Start of the log"
                  : null}
          </div>
        </Card>

        <EntryDetail
          entry={selected}
          entryId={search.entry}
          onResource={(id) => {
            setResourceDraft(id);
            update({ resource: id, entry: undefined });
          }}
        />
      </div>
    </div>
  );
}

function EntryDetail({
  entry,
  entryId,
  onResource,
}: {
  entry: ChangeLogEntry | null;
  entryId: number | undefined;
  onResource: (id: string) => void;
}) {
  const { agentName } = useWorkspace();
  // An entry linked from elsewhere may be older than the loaded pages.
  const fetched = useQuery({
    queryKey: keys.logEntry(entryId),
    queryFn: ({ signal }) => api.get<ChangeLogEntry>(`/v1/logs/${entryId}`, undefined, signal),
    enabled: entry === null && entryId !== undefined,
  });
  const shown = entry ?? fetched.data ?? null;
  if (!shown) {
    return (
      <Card className="min-w-0 flex-[1_1_380px]">
        <Empty>Select an entry.</Empty>
      </Card>
    );
  }
  const taskId =
    shown.table === "tasks"
      ? shown.record_key
      : shown.table === "leases" || shown.table === "changes" || shown.table === "tags"
        ? (shown.resources.find((id) => id !== shown.record_key) ?? shown.resources[0])
        : undefined;
  return (
    <Card aria-label="Selected entry" className="flex min-w-0 flex-[1_1_380px] flex-col">
      <CardHeader>
        <CardTitle>
          #{shown.id} · {shown.table} {shown.change.toUpperCase()}
        </CardTitle>
        <span className="flex-1" />
        <ActorKindBadge kind={shown.actor_kind} />
      </CardHeader>
      <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
        <Prop label="At" mono>
          {dateTime(shown.occurred_at)}
        </Prop>
        <Prop label="Actor">{actorLabel(shown, agentName)}</Prop>
        <Prop label="Operation" mono>
          {shown.operation ?? "—"}
        </Prop>
        <Prop label="Transaction" mono>
          tx {shown.transaction_id}
        </Prop>
        <Prop label="Request" mono title={shown.request_id ?? undefined}>
          {shown.request_id ?? "—"}
        </Prop>
        <Prop label="Record" mono className="text-link" title={shown.record_key}>
          {shown.record_key}
        </Prop>
      </div>
      <JsonDiff entry={shown} />
      <p className="m-0 border-t border-border px-3.5 py-2.5 text-xs leading-[18px] text-muted-foreground">
        Secret columns are removed by the <span className="font-mono text-soft">record_change</span>{" "}
        trigger before the row is stored, so the browser never receives them.
      </p>
      <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
        {taskId && (
          <Link
            to="/tasks/$taskId"
            params={{ taskId }}
            className="inline-flex h-8 items-center rounded-[7px] border border-border-strong bg-surface px-3 text-xs text-foreground hover:bg-surface-2 hover:text-foreground"
          >
            Open task
          </Link>
        )}
        <Button
          size="lg"
          onClick={() => void copy(shown.record_key).then((ok) => ok && toast.success("Copied"))}
        >
          Copy record key
        </Button>
        {shown.resources[0] && (
          <Button size="lg" onClick={() => onResource(taskId ?? shown.resources[0] ?? "")}>
            History of this resource
          </Button>
        )}
      </div>
    </Card>
  );
}

function show(value: JsonValue | undefined): string {
  return JSON.stringify(value ?? null);
}

/** The row as JSON, with the fields the change moved shown before and after. */
function JsonDiff({ entry }: { entry: ChangeLogEntry }) {
  const before = (entry.before ?? {}) as Record<string, JsonValue>;
  const after = (entry.after ?? {}) as Record<string, JsonValue>;
  const fields = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
  const line = (mark: string, text: string, tone: string, key: string) => (
    <div key={key} className={cn("px-3.5 font-mono text-xs leading-5 whitespace-pre", tone)}>
      <span className="inline-block w-3.5 text-faint">{mark}</span>
      {text}
    </div>
  );
  return (
    <div className="overflow-x-auto border-t border-border bg-[#0d0d0f] py-2">
      {line("", "{", "", "open")}
      {fields.flatMap((name) => {
        const changed = entry.change === "update" ? name in entry.delta : true;
        if (!changed) return [line("", `  "${name}": ${show(after[name])},`, "text-soft", name)];
        const lines = [];
        if (name in before)
          lines.push(
            line(
              "−",
              `  "${name}": ${show(before[name])},`,
              "bg-[#fdecec] text-foreground",
              `${name}-]`,
            ),
          );
        if (name in after)
          lines.push(
            line(
              "+",
              `  "${name}": ${show(after[name])},`,
              "bg-[#e1f3f0] text-foreground",
              `${name}+`,
            ),
          );
        return lines;
      })}
      {line("", "}", "", "close")}
    </div>
  );
}
