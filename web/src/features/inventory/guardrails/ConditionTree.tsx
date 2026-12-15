/**
 * The visual half of the guardrail editor: one condition tree, each node
 * editable in place. After a simulation, every node shows what it found.
 */
import { Button } from "@/components/ui/button";
import {
  childPath,
  NODE_KINDS,
  NODE_LABELS,
  type NodeKind,
  newNode,
  notChildPath,
} from "@/domain/guardrails";
import { type NodeFlag, type NodeUsage, nodeFlag } from "@/domain/usage";
import type { Condition } from "@/gen/Condition";
import type { NodeVerdict } from "@/gen/NodeVerdict";
import { cn } from "@/lib/utils";

const RESULT_STYLE: Record<NodeVerdict, string> = {
  matched: "border-l-4 border-l-emerald-500 bg-emerald-500/5",
  not_matched: "border-l-4 border-l-border-strong",
  skipped: "border-l-4 border-l-border opacity-50",
};

const FIELD =
  "h-7 rounded-[7px] border border-border-strong bg-surface px-2 text-xs text-foreground";

export type TreeProps = {
  node: Condition;
  /** The path of the node, as the API names it: `when`, `when.of[1]`. */
  path: string;
  results: ReadonlyMap<string, NodeVerdict>;
  /** What analytics saw each node do over the window, by path; absent without analytics. */
  usage?: ReadonlyMap<string, NodeUsage>;
  /** Replaces this node; `null` removes it from its group. */
  onChange: (next: Condition | null) => void;
  /** Whether the node is the root, which cannot be removed. */
  root?: boolean;
};

export function ConditionTree({ node, path, results, usage, onChange, root = false }: TreeProps) {
  const result = results.get(path);
  const remove = !root && (
    <Button size="sm" variant="ghost" aria-label={`Remove ${path}`} onClick={() => onChange(null)}>
      Remove
    </Button>
  );
  return (
    <div
      data-path={path}
      data-result={result}
      className={cn(
        "flex flex-col gap-2 rounded-lg border border-border p-2",
        result && RESULT_STYLE[result],
      )}
    >
      <div className="flex flex-wrap items-center gap-2">
        <select
          aria-label={`Kind of ${path}`}
          className={FIELD}
          value={node.type}
          onChange={(event) => onChange(retype(node, event.target.value as NodeKind))}
        >
          {NODE_KINDS.map((kind) => (
            <option key={kind} value={kind}>
              {NODE_LABELS[kind]}
            </option>
          ))}
        </select>
        <Leaf node={node} path={path} onChange={onChange} />
        {result && (
          <span className="text-[11px] text-muted-foreground">{result.replace("_", " ")}</span>
        )}
        {usage && <UsageBadge usage={usage.get(path)} />}
        {remove}
      </div>
      {(node.type === "all" || node.type === "any") && (
        <div className="ml-4 flex flex-col gap-2">
          {node.of.map((child, index) => (
            <ConditionTree
              // The index is the node's identity: its path.
              key={childPath(path, index)}
              node={child}
              path={childPath(path, index)}
              results={results}
              usage={usage}
              onChange={(next) =>
                onChange({
                  ...node,
                  of:
                    next === null
                      ? node.of.filter((_, at) => at !== index)
                      : node.of.map((existing, at) => (at === index ? next : existing)),
                })
              }
            />
          ))}
          <div>
            <Button
              size="sm"
              onClick={() => onChange({ ...node, of: [...node.of, newNode("path_matches")] })}
            >
              Add a condition
            </Button>
          </div>
        </div>
      )}
      {node.type === "not" && (
        <div className="ml-4">
          <ConditionTree
            node={node.of}
            path={notChildPath(path)}
            results={results}
            usage={usage}
            onChange={(next) => next && onChange({ ...node, of: next })}
          />
        </div>
      )}
    </div>
  );
}

/** Keeps what carries over when a node changes kind. */
function retype(node: Condition, kind: NodeKind): Condition {
  if (kind === node.type) return node;
  const children = node.type === "all" || node.type === "any" ? node.of : null;
  if ((kind === "all" || kind === "any") && children) return { type: kind, of: children };
  if (kind === "not" && children?.[0]) return { type: "not", of: children[0] };
  if ((kind === "all" || kind === "any") && node.type === "not") {
    return { type: kind, of: [node.of] };
  }
  return newNode(kind);
}

function Leaf({
  node,
  path,
  onChange,
}: {
  node: Condition;
  path: string;
  onChange: (next: Condition) => void;
}) {
  switch (node.type) {
    case "path_matches":
    case "ref_matches":
      return (
        <input
          aria-label={`Pattern of ${path}`}
          className={cn(FIELD, "w-56 font-mono")}
          value={node.pattern}
          onChange={(event) => onChange({ ...node, pattern: event.target.value })}
        />
      );
    case "change_size_over":
      return (
        <span className="flex items-center gap-1 text-xs">
          <input
            aria-label={`Files of ${path}`}
            className={cn(FIELD, "w-16")}
            inputMode="numeric"
            placeholder="files"
            value={node.files ?? ""}
            onChange={(event) =>
              onChange({ ...node, files: toCount(event.target.value) } as Condition)
            }
          />
          files or
          <input
            aria-label={`Lines of ${path}`}
            className={cn(FIELD, "w-20")}
            inputMode="numeric"
            placeholder="lines"
            value={node.lines ?? ""}
            onChange={(event) =>
              onChange({ ...node, lines: toCount(event.target.value) } as Condition)
            }
          />
          lines
        </span>
      );
    case "actor_kind":
      return (
        <select
          aria-label={`Actor of ${path}`}
          className={FIELD}
          value={node.is}
          onChange={(event) => onChange({ ...node, is: event.target.value as typeof node.is })}
        >
          <option value="agent">an agent</option>
          <option value="user">a person</option>
          <option value="operator">an operator</option>
        </select>
      );
    case "check_status":
      return (
        <span className="flex items-center gap-1">
          <input
            aria-label={`Check of ${path}`}
            className={cn(FIELD, "w-32 font-mono")}
            value={node.name}
            onChange={(event) => onChange({ ...node, name: event.target.value })}
          />
          <select
            aria-label={`Status of ${path}`}
            className={FIELD}
            value={node.is}
            onChange={(event) => onChange({ ...node, is: event.target.value as typeof node.is })}
          >
            <option value="passed">passed</option>
            <option value="failed">failed</option>
            <option value="missing">missing</option>
          </select>
        </span>
      );
    default:
      return null;
  }
}

/** A count from a text field; empty is no limit. */
function toCount(text: string): number | undefined {
  const value = Number.parseInt(text, 10);
  return Number.isFinite(value) && value >= 0 ? value : undefined;
}

const FLAG_TEXT: Record<NodeFlag, string> = {
  never: "never held: dead?",
  always: "always held: needed?",
};

/** How often a node held over the window, and whether it never or always did. */
export function UsageBadge({ usage }: { usage: NodeUsage | undefined }) {
  if (!usage || usage.evaluations === 0) {
    return <span className="text-[11px] text-muted-foreground">not looked at</span>;
  }
  const flag = nodeFlag(usage);
  return (
    <span
      data-flag={flag ?? undefined}
      className={cn(
        "text-[11px]",
        flag ? "font-semibold text-status-validating" : "text-muted-foreground",
      )}
    >
      held {usage.matches}/{usage.evaluations}
      {flag ? ` · ${FLAG_TEXT[flag]}` : ""}
    </span>
  );
}
