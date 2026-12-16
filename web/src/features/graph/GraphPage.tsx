import "@xyflow/react/dist/style.css";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import {
  Background,
  BackgroundVariant,
  Controls,
  type Edge,
  Handle,
  MiniMap,
  type Node,
  type NodeProps,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useReactFlow,
} from "@xyflow/react";
import ELK from "elkjs/lib/elk-api.js";
import { useEffect, useMemo, useState } from "react";
import { useChanges, useRepositories, useTasks } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Kbd } from "@/components/ui/kbd";
import { Planned } from "@/components/ui/planned";
import { Prop } from "@/components/ui/prop";
import { StatusDot } from "@/components/ui/status-dot";
import { age, changeLabel, countdown, shortSha, taskLabel } from "@/domain/format";
import {
  changeStatusLabel,
  changeTone,
  leaseIsLive,
  type Tone,
  taskStatusLabel,
  taskTone,
} from "@/domain/status";
import { useHotkeys } from "@/hooks/use-hotkeys";
import { useNow } from "@/hooks/use-now";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

/** ELK runs in a Web Worker, so laying out a large project never blocks the page. */
const elk = new ELK({
  workerFactory: () => new Worker(new URL("elkjs/lib/elk-worker.min.js", import.meta.url)),
});

const NODE_W = 210;
const NODE_H = 72;
const TONE_COLORS: Record<Tone, string> = {
  ready: "#5d6371",
  claimed: "#1d4fb8",
  proposed: "#6941c6",
  validating: "#8a5a00",
  validated: "#0a5e56",
  done: "#0a5e56",
  stale: "#b5470f",
  failed: "#b4232a",
};

type GraphNodeData = {
  kind: "repository" | "task" | "change";
  tone: Tone;
  caption: string;
  title: string;
  detail: string;
  detailTone?: string;
};
type GraphNode = Node<GraphNodeData, "magentos">;

function MagentosNode({ data, selected }: NodeProps<GraphNode>) {
  return (
    <div
      className={cn(
        "box-border flex flex-col gap-[3px] rounded-lg border border-border-strong bg-surface px-2.5 py-2 text-xs",
        selected && "border-primary shadow-[0_0_0_3px_#d1246e33]",
      )}
      style={{ width: NODE_W, height: NODE_H }}
    >
      {data.kind !== "repository" && (
        <Handle
          type="target"
          position={Position.Left}
          className="!size-2 !border-2 !border-background !bg-[#9aa0ad]"
        />
      )}
      <span className="flex items-center gap-1.5">
        <StatusDot tone={data.tone} className="size-2.5" />
        <span className="truncate font-mono text-xs text-muted-foreground">{data.caption}</span>
      </span>
      <b className="truncate font-semibold">{data.title}</b>
      <span
        className="truncate text-xs text-muted-foreground"
        style={data.detailTone ? { color: data.detailTone } : undefined}
      >
        {data.detail}
      </span>
      {data.kind !== "change" && (
        <Handle
          type="source"
          position={Position.Right}
          className="!size-2 !border-2 !border-background !bg-[#9aa0ad]"
        />
      )}
    </div>
  );
}

const nodeTypes = { magentos: MagentosNode };

export function GraphPage() {
  return (
    <ReactFlowProvider>
      <Graph />
    </ReactFlowProvider>
  );
}

function Graph() {
  const { node: selectedId, finished = false } = useSearch({ from: "/graph" });
  const navigate = useNavigate({ from: "/graph" });
  const { projectId, agentName } = useWorkspace();
  const now = useNow(5000);
  const repositories = useRepositories(projectId);
  const tasks = useTasks(projectId);
  const changes = useChanges(projectId);
  const flow = useReactFlow();
  const [positions, setPositions] = useState<Map<string, { x: number; y: number }>>(new Map());

  const { nodes, edges } = useMemo(() => {
    const taskList = (tasks.data?.tasks ?? []).filter(
      (task) => finished || !["completed", "cancelled"].includes(task.status),
    );
    const shownTasks = new Set(taskList.map((task) => task.id));
    const nodes: GraphNode[] = [];
    const edges: Edge[] = [];
    for (const repository of repositories.data?.repositories ?? []) {
      nodes.push({
        id: repository.id,
        type: "magentos",
        position: { x: 0, y: 0 },
        data: {
          kind: "repository",
          tone: "done",
          caption: "repository",
          title: repository.name,
          detail: repository.default_ref.replace("refs/heads/", ""),
        },
      });
    }
    for (const task of taskList) {
      const live = leaseIsLive(task.status, task.lease, now);
      nodes.push({
        id: task.id,
        type: "magentos",
        position: { x: 0, y: 0 },
        data: {
          kind: "task",
          tone: taskTone(task, now),
          caption: taskLabel(task.id),
          title: task.title,
          detail: live
            ? `${agentName(task.lease?.holder_id)} · ep ${task.lease?.epoch}`
            : taskStatusLabel(task.status).toLowerCase(),
          detailTone: taskTone(task, now) === "stale" ? "#ec835a" : undefined,
        },
      });
      edges.push({
        id: `${task.repository_id}-${task.id}`,
        source: task.repository_id,
        target: task.id,
      });
    }
    for (const change of changes.data?.changes ?? []) {
      if (!shownTasks.has(change.task_id)) continue;
      nodes.push({
        id: change.id,
        type: "magentos",
        position: { x: 0, y: 0 },
        data: {
          kind: "change",
          tone: changeTone(change.status),
          caption: changeLabel(change.id),
          title: change.branch,
          detail: `${changeStatusLabel(change.status).toLowerCase()} · ${shortSha(change.result_sha)}`,
        },
      });
      const open = change.status === "proposed" || change.status === "validating";
      edges.push({
        id: `${change.task_id}-${change.id}`,
        source: change.task_id,
        target: change.id,
        animated: open,
        style: open ? { stroke: "#d1246e", strokeWidth: 2 } : undefined,
      });
    }
    return { nodes, edges };
  }, [repositories.data, tasks.data, changes.data, finished, now, agentName]);

  // Re-layout only when the set of nodes or edges changes, not on every tick.
  const shape = useMemo(
    () => JSON.stringify([nodes.map((node) => node.id), edges.map((edge) => edge.id)]),
    [nodes, edges],
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: `shape` stands for nodes and edges.
  useEffect(() => {
    let cancelled = false;
    void elk
      .layout({
        id: "root",
        layoutOptions: {
          "elk.algorithm": "layered",
          "elk.direction": "RIGHT",
          "elk.layered.spacing.nodeNodeBetweenLayers": "60",
          "elk.spacing.nodeNode": "28",
        },
        children: nodes.map((node) => ({ id: node.id, width: NODE_W, height: NODE_H })),
        edges: edges.map((edge) => ({
          id: edge.id,
          sources: [edge.source],
          targets: [edge.target],
        })),
      })
      .then((graph) => {
        if (cancelled) return;
        setPositions(
          new Map(
            (graph.children ?? []).map((child) => [child.id, { x: child.x ?? 0, y: child.y ?? 0 }]),
          ),
        );
        requestAnimationFrame(() => void flow.fitView({ padding: 0.15, duration: 200 }));
      });
    return () => {
      cancelled = true;
    };
  }, [shape]);

  const laidOut = nodes.map((node) => ({
    ...node,
    position: positions.get(node.id) ?? node.position,
    selected: node.id === selectedId,
  }));
  useHotkeys({ f: () => void flow.fitView({ padding: 0.15, duration: 200 }) });

  const task = tasks.data?.tasks.find((candidate) => candidate.id === selectedId);
  const change = changes.data?.changes.find((candidate) => candidate.id === selectedId);
  const taskChanges = (changes.data?.changes ?? []).filter(
    (candidate) => candidate.task_id === task?.id,
  );

  return (
    <div className="flex flex-col gap-3 px-[clamp(16px,3vw,40px)] pt-3.5 pb-6">
      <div className="flex flex-wrap items-center gap-2">
        <h1 className="m-0 mr-1.5 text-lg font-semibold">Task graph</h1>
        <span className="text-xs text-muted-foreground">
          repository → task → change · {nodes.length} nodes · {edges.length} edges
        </span>
        <span className="flex-1" />
        <Button
          aria-pressed={finished}
          className={cn(finished && "bg-surface-2")}
          onClick={() =>
            void navigate({ search: (prev) => ({ ...prev, finished: !finished || undefined }) })
          }
        >
          Show finished
        </Button>
        <Button onClick={() => void flow.fitView({ padding: 0.15, duration: 200 })}>
          Fit <Kbd>F</Kbd>
        </Button>
      </div>

      <div className="flex flex-wrap items-stretch gap-3">
        <Card
          aria-label="Ownership graph"
          className="relative h-[540px] min-w-0 flex-[999_1_640px] bg-[#0d0d0f]"
        >
          {nodes.length === 0 ? (
            <Empty className="pt-24">{tasks.isPending ? "Loading…" : "Nothing to draw yet."}</Empty>
          ) : (
            <ReactFlow
              nodes={laidOut}
              edges={edges}
              nodeTypes={nodeTypes}
              colorMode="dark"
              nodesDraggable={false}
              nodesConnectable={false}
              minZoom={0.2}
              proOptions={{ hideAttribution: true }}
              onNodeClick={(_, node) =>
                void navigate({ search: (prev) => ({ ...prev, node: node.id }), replace: true })
              }
              onPaneClick={() =>
                void navigate({ search: (prev) => ({ ...prev, node: undefined }), replace: true })
              }
            >
              <Background variant={BackgroundVariant.Dots} gap={18} size={1} color="#26262b" />
              <Controls showInteractive={false} position="bottom-left" />
              <MiniMap
                position="bottom-right"
                pannable
                zoomable
                nodeColor={(node) => TONE_COLORS[(node.data as GraphNodeData).tone]}
                maskColor="#f4f5f7cc"
              />
            </ReactFlow>
          )}
        </Card>

        <Card aria-label="Selected node" className="flex min-w-0 flex-[1_1_300px] flex-col">
          {task ? (
            <>
              <CardHeader>
                <StatusDot tone={taskTone(task, now)} />
                <CardTitle className="truncate">{task.title}</CardTitle>
              </CardHeader>
              <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
                <Prop label="Task" mono>
                  {taskLabel(task.id)}
                </Prop>
                <Prop label="Status">{taskStatusLabel(task.status)}</Prop>
                <Prop label="Holder">
                  {leaseIsLive(task.status, task.lease, now) && task.lease
                    ? `${agentName(task.lease.holder_id)} · epoch ${task.lease.epoch} · ${countdown(task.lease.expires_at, now)} left`
                    : "—"}
                </Prop>
                <Prop label="Base" mono>
                  {shortSha(task.base_sha)}
                </Prop>
                <Prop label="Changes">{taskChanges.length}</Prop>
                <Prop label="Age">{age(task.created_at, now)}</Prop>
              </div>
              <span className="flex-1" />
              <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
                <Link
                  to="/tasks/$taskId"
                  params={{ taskId: task.id }}
                  className="inline-flex h-7 items-center gap-1.5 rounded-[7px] border border-border-strong bg-surface px-2.5 text-xs text-foreground hover:bg-surface-2 hover:text-foreground"
                >
                  Open task
                </Link>
              </div>
            </>
          ) : change ? (
            <>
              <CardHeader>
                <StatusDot tone={changeTone(change.status)} />
                <CardTitle>{changeLabel(change.id)}</CardTitle>
              </CardHeader>
              <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
                <Prop label="Status">{changeStatusLabel(change.status)}</Prop>
                <Prop label="Agent">{agentName(change.proposed_by)}</Prop>
                <Prop label="Result" mono>
                  {change.branch} @ {shortSha(change.result_sha)}
                </Prop>
                <Prop label="Base" mono>
                  {shortSha(change.base_sha)}
                </Prop>
              </div>
              <span className="flex-1" />
              <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
                <Link
                  to="/changes"
                  search={{ change: change.id, status: "all" }}
                  className="inline-flex h-7 items-center rounded-[7px] border border-border-strong bg-surface px-2.5 text-xs text-foreground hover:bg-surface-2 hover:text-foreground"
                >
                  Open in review queue
                </Link>
              </div>
            </>
          ) : (
            <Empty>Select a task or a change.</Empty>
          )}
          <div className="px-3.5 pb-3">
            <Planned title="Dependencies">
              Task dependencies and the critical path are not in the data model yet; the graph shows
              ownership today and gains dependency edges when tasks can block each other.
            </Planned>
          </div>
        </Card>
      </div>
    </div>
  );
}
