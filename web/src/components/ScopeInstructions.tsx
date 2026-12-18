/**
 * What the tasks of a node receive at the head of their prompt: one line per
 * block, in the order of delivery, with where it comes from, what it
 * replaces, and whether it is locked; and how full the preamble is against
 * the limit a task receives (docs/INSTRUCTIONS.md). The API resolves; this
 * panel says what it resolved.
 */
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useAgents, useRepositories, useScopeInstructions } from "@/api/queries";
import { Card } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Tag } from "@/components/ui/tag";
import { type Badge, badgesOf, gauge, kibibytes } from "@/domain/instructions";
import type { InstructionScope } from "@/gen/InstructionScope";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

const TONE: Record<Badge["tone"], string> = {
  here: "border-status-done text-status-done",
  inherited: "",
  replaces: "border-status-validating text-status-validating",
  locked: "border-destructive text-destructive",
};

/** The blocks a node's tasks receive. `nameOf` names the nodes it mentions. */
export function ScopeInstructions({
  scope,
  id,
  nameOf,
}: {
  scope: InstructionScope;
  id: string;
  nameOf?: (scope: InstructionScope, id: string) => string | null;
}) {
  const view = useScopeInstructions(scope, id);
  if (view.isError) return <Empty>The instructions could not be read.</Empty>;
  if (!view.data) return <Empty>Loading…</Empty>;
  const { entries, rendered_bytes, limit_bytes } = view.data;
  const fill = gauge(rendered_bytes, limit_bytes);
  return (
    <Card aria-label="Instructions" className="flex flex-col gap-3 p-3.5">
      <div className="flex flex-col gap-1">
        <div className="flex items-center justify-between text-xs">
          <span>
            {entries.length} block(s) · {kibibytes(rendered_bytes)} of {kibibytes(limit_bytes)}
          </span>
          {fill.over && <span className="text-destructive">Over the limit: tasks go back</span>}
        </div>
        <div
          role="progressbar"
          aria-label="Size of the preamble"
          aria-valuemin={0}
          aria-valuemax={limit_bytes}
          aria-valuenow={rendered_bytes}
          className="h-1.5 overflow-hidden rounded-full bg-surface-2"
        >
          <div
            className={cn("h-full", fill.over ? "bg-destructive" : "bg-status-done")}
            style={{ width: `${Math.round(fill.share * 100)}%` }}
          />
        </div>
      </div>
      {entries.length === 0 ? (
        <p className="m-0 text-xs text-muted-foreground">
          No instruction reaches this {scope}. Assign one from the{" "}
          <Link to="/inventory" search={{ kind: "instructions", tab: "list" }}>
            inventory
          </Link>
          .
        </p>
      ) : (
        <ol className="m-0 flex list-none flex-col gap-1.5 p-0">
          {entries.map((entry) => (
            <li
              key={entry.name}
              className="flex flex-wrap items-center gap-2 border-t border-row pt-1.5 text-xs first:border-t-0 first:pt-0"
            >
              <span className="font-mono font-semibold">## {entry.name}</span>
              <span className="text-muted-foreground">v{entry.version}</span>
              {badgesOf(entry, nameOf).map((badge) => (
                <Tag key={badge.label} className={TONE[badge.tone]}>
                  {badge.label}
                </Tag>
              ))}
            </li>
          ))}
        </ol>
      )}
      {scope === "agent" && (
        <p className="m-0 text-[11px] text-muted-foreground">
          Blocks assigned to a repository depend on the task, and are not shown here.
        </p>
      )}
    </Card>
  );
}

/**
 * The instructions of a project and of what it holds: a choice of node, then
 * what its tasks receive.
 */
export function ProjectInstructions({ project }: { project: { id: string; name: string } }) {
  const { organization } = useWorkspace();
  const repositories = useRepositories(project.id);
  const agents = useAgents(project.id, true);
  const [node, setNode] = useState<{ scope: InstructionScope; id: string }>({
    scope: "project",
    id: project.id,
  });
  const nodes = [
    { scope: "project" as const, id: project.id, name: project.name },
    ...(repositories.data?.repositories ?? []).map((repository) => ({
      scope: "repository" as const,
      id: repository.id,
      name: repository.name,
    })),
    ...(agents.data?.agents ?? []).map((agent) => ({
      scope: "agent" as const,
      id: agent.id,
      name: agent.name,
    })),
  ];
  const nameOf = (scope: InstructionScope, id: string) =>
    scope === "organization" && id === organization?.id
      ? organization.name
      : (nodes.find((candidate) => candidate.scope === scope && candidate.id === id)?.name ?? null);
  return (
    <div className="flex flex-col gap-2">
      <label className="flex items-center gap-2 text-xs">
        Show for
        <select
          aria-label="Node"
          className="h-8 rounded-md border border-border bg-surface px-2 text-xs"
          value={`${node.scope}:${node.id}`}
          onChange={(event) => {
            const [scope, id] = event.target.value.split(":") as [InstructionScope, string];
            setNode({ scope, id });
          }}
        >
          {nodes.map((candidate) => (
            <option
              key={`${candidate.scope}:${candidate.id}`}
              value={`${candidate.scope}:${candidate.id}`}
            >
              {candidate.scope === "project"
                ? "this project"
                : `${candidate.scope} ${candidate.name}`}
            </option>
          ))}
        </select>
      </label>
      <ScopeInstructions scope={node.scope} id={node.id} nameOf={nameOf} />
    </div>
  );
}
