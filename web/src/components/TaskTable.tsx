import { Link, useNavigate } from "@tanstack/react-router";
import {
  type ColumnDef,
  flexRender,
  getCoreRowModel,
  type Row,
  useReactTable,
} from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useMemo, useRef, useState } from "react";
import { ReleaseLeaseDialog } from "@/components/operations/ReleaseLeaseDialog";
import { Empty } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import { StatusDot } from "@/components/ui/status-dot";
import { age, countdown, taskLabel } from "@/domain/format";
import {
  leaseFractionLeft,
  leaseIsLive,
  leaseIsStuck,
  TASK_GROUPS,
  type Tone,
  taskStatusLabel,
  taskTone,
} from "@/domain/status";
import { TASK_RELEASE } from "@/gen/ops";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

const GRID =
  "grid grid-cols-[18px_76px_minmax(160px,1fr)_112px_128px_32px_88px_44px] items-center gap-2.5";

type Item =
  | { kind: "group"; name: string; tone: Tone; count: number }
  | { kind: "row"; row: Row<TaskListItem> };

/**
 * The dense task list: grouped by state on the overview, flat on the task
 * page. J and K move, Enter opens, R releases the selected lease.
 */
export function TaskTable({
  tasks,
  grouped,
  maxHeight = 520,
}: {
  tasks: TaskListItem[];
  grouped: boolean;
  maxHeight?: number;
}) {
  const { agentName, project, offers } = useWorkspace();
  const navigate = useNavigate();
  const now = useNow(1000);
  const maxLease = project?.max_lease_seconds ?? 300;
  const [selected, setSelected] = useState(0);
  const [releasing, setReleasing] = useState<TaskListItem | null>(null);
  const scroller = useRef<HTMLDivElement>(null);

  const columns = useMemo<ColumnDef<TaskListItem>[]>(
    () => [
      {
        id: "dot",
        header: "",
        cell: ({ row }) => (
          <StatusDot
            tone={taskTone(row.original, now)}
            label={taskStatusLabel(row.original.status)}
          />
        ),
      },
      {
        id: "id",
        header: "ID",
        cell: ({ row }) => (
          <span className="font-mono text-xs text-faint" title={row.original.id}>
            {taskLabel(row.original.id)}
          </span>
        ),
      },
      {
        accessorKey: "title",
        header: "TITLE",
        cell: ({ row }) => <span className="truncate">{row.original.title}</span>,
      },
      {
        accessorKey: "status",
        header: "STATUS",
        cell: ({ row }) => {
          const stuck = leaseIsStuck(row.original.status, row.original.lease, now);
          return (
            <span
              className={cn("truncate text-xs text-muted-foreground", stuck && "text-status-stale")}
            >
              {stuck ? "lease expired" : taskStatusLabel(row.original.status)}
            </span>
          );
        },
      },
      {
        id: "holder",
        header: "HOLDER",
        cell: ({ row }) => {
          const lease = row.original.lease;
          const held =
            leaseIsLive(row.original.status, lease, now) ||
            leaseIsStuck(row.original.status, lease, now);
          return (
            <span className="truncate text-soft">{held ? agentName(lease?.holder_id) : "—"}</span>
          );
        },
      },
      {
        id: "epoch",
        header: "EP",
        cell: ({ row }) => (
          <span className="font-mono text-xs text-muted-foreground">
            {row.original.lease?.epoch ?? 0}
          </span>
        ),
      },
      {
        id: "ttl",
        header: "TTL",
        cell: ({ row }) => {
          const { status, lease } = row.original;
          const live = leaseIsLive(status, lease, now);
          const stuck = leaseIsStuck(status, lease, now);
          if (!live && !stuck) return <span className="text-xs text-faint">—</span>;
          const fraction = live ? leaseFractionLeft(lease, maxLease, now) : 1;
          return (
            <span
              className="flex items-center gap-1.5"
              title={lease ? `${countdown(lease.expires_at, now)} left` : undefined}
            >
              <span className="h-1 flex-1 overflow-hidden rounded bg-border">
                <span
                  className={cn("block h-1", stuck ? "bg-status-stale/50" : "bg-status-claimed")}
                  style={{ width: `${Math.round(fraction * 100)}%` }}
                />
              </span>
            </span>
          );
        },
      },
      {
        id: "age",
        header: "AGE",
        cell: ({ row }) => (
          <span className="font-mono text-xs text-faint">{age(row.original.created_at, now)}</span>
        ),
      },
    ],
    [agentName, maxLease, now],
  );

  const table = useReactTable({
    data: tasks,
    columns,
    getCoreRowModel: getCoreRowModel(),
    getRowId: (task) => task.id,
  });
  const rows = table.getRowModel().rows;

  const items = useMemo<Item[]>(() => {
    if (!grouped) return rows.map((row) => ({ kind: "row", row }));
    return TASK_GROUPS.flatMap((group) => {
      const members = rows.filter((row) => group.statuses.includes(row.original.status)).reverse(); // newest first inside a group
      if (
        members.length === 0 ||
        group.statuses.includes("completed") ||
        group.statuses.includes("cancelled")
      ) {
        return [];
      }
      return [
        { kind: "group", name: group.name, tone: group.tone, count: members.length } as Item,
        ...members.map((row) => ({ kind: "row", row }) as Item),
      ];
    });
  }, [rows, grouped]);
  const rowIndexes = items.flatMap((item, index) => (item.kind === "row" ? [index] : []));

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller.current,
    estimateSize: (index) => (items[index]?.kind === "group" ? 30 : 34),
    overscan: 12,
  });

  const selectedIndex = rowIndexes[Math.min(selected, rowIndexes.length - 1)];
  const selectedTask = selectedIndex !== undefined ? items[selectedIndex] : undefined;
  const current = selectedTask?.kind === "row" ? selectedTask.row.original : null;

  const move = (delta: number) => {
    if (rowIndexes.length === 0) return;
    const next = Math.max(0, Math.min(rowIndexes.length - 1, selected + delta));
    setSelected(next);
    const index = rowIndexes[next];
    if (index !== undefined) virtualizer.scrollToIndex(index, { align: "auto" });
  };
  useHotkeys({
    j: () => move(1),
    k: () => move(-1),
    enter: () => {
      if (current) void navigate({ to: "/tasks/$taskId", params: { taskId: current.id } });
    },
    r: () => {
      if (
        current &&
        offers(TASK_RELEASE) &&
        current.lease &&
        (current.status === "claimed" || current.status === "running")
      ) {
        setReleasing(current);
      }
    },
  });

  if (tasks.length === 0) return <Empty>No tasks match.</Empty>;

  return (
    <div className="overflow-x-auto">
      <div className="min-w-[760px]">
        {table.getHeaderGroups().map((headerGroup) => (
          <div
            key={headerGroup.id}
            className={cn(
              GRID,
              "h-7 border-b border-row px-3.5 text-[11px] font-semibold text-faint",
            )}
          >
            {headerGroup.headers.map((header) => (
              <span key={header.id}>
                {flexRender(header.column.columnDef.header, header.getContext())}
              </span>
            ))}
          </div>
        ))}
        <div ref={scroller} className="overflow-y-auto" style={{ maxHeight }}>
          <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((virtual) => {
              const item = items[virtual.index];
              if (!item) return null;
              const style = { transform: `translateY(${virtual.start}px)`, height: virtual.size };
              if (item.kind === "group") {
                return (
                  <div
                    key={`group-${item.name}`}
                    className="absolute inset-x-0 top-0 flex items-center gap-2 border-b border-row bg-[#0e0e10] px-3.5 text-xs font-semibold text-soft"
                    style={style}
                  >
                    <StatusDot tone={item.tone} />
                    {item.name}
                    <span className="text-xs font-normal text-muted-foreground">{item.count}</span>
                  </div>
                );
              }
              const isSelected = virtual.index === selectedIndex;
              return (
                <Link
                  key={item.row.id}
                  to="/tasks/$taskId"
                  params={{ taskId: item.row.original.id }}
                  onFocus={() => setSelected(rowIndexes.indexOf(virtual.index))}
                  className={cn(
                    GRID,
                    "absolute inset-x-0 top-0 border-b border-row px-3.5 text-[13px] whitespace-nowrap text-[#e4e4e7] hover:bg-hover hover:text-[#e4e4e7]",
                    isSelected &&
                      "bg-selected shadow-[inset_2px_0_0_var(--primary)] hover:bg-selected",
                  )}
                  style={style}
                >
                  {item.row.getVisibleCells().map((cell) => (
                    <span key={cell.id} className="flex min-w-0 items-center">
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </span>
                  ))}
                </Link>
              );
            })}
          </div>
        </div>
      </div>
      {releasing && (
        <ReleaseLeaseDialog
          task={releasing}
          open
          onOpenChange={(open) => {
            if (!open) setReleasing(null);
          }}
        />
      )}
    </div>
  );
}

export function TaskTableHints() {
  return (
    <span className="text-xs text-muted-foreground">
      <Kbd>J</Kbd> <Kbd>K</Kbd> move · <Kbd>↵</Kbd> open · <Kbd>R</Kbd> release
    </span>
  );
}
