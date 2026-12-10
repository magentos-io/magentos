/**
 * The Atelier's reading of the agents: what each one is doing, as a phase its
 * character acts out, and the few figures the console derives from tasks and
 * changes (levels, the week's deliveries). Nothing here is invented: a figure
 * the API cannot back is left out.
 */
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AttemptActivity } from "@/gen/AttemptActivity";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { Activity } from "./agents";

/** What an agent is seen doing, one pose of its character per phase. */
export type Phase =
  | "idle"
  | "preparing"
  | "harness"
  | "waiting"
  | "checks"
  | "publishing"
  | "finished"
  | "draining"
  | "stuck"
  | "disabled";

export const PHASES: readonly Phase[] = [
  "idle",
  "preparing",
  "harness",
  "waiting",
  "checks",
  "publishing",
  "finished",
  "draining",
  "stuck",
  "disabled",
];

export const PHASE_LABEL: Record<Phase, string> = {
  idle: "Waiting for a task",
  preparing: "Preparing its workspace",
  harness: "Coding",
  waiting: "Waiting for your reply",
  checks: "Running checks",
  publishing: "Publishing",
  finished: "Delivered!",
  draining: "Paused",
  stuck: "Needs help",
  disabled: "Disabled",
};

/** The phases where the agent holds a lease and works on it. */
export const WORKING: readonly Phase[] = [
  "preparing",
  "harness",
  "waiting",
  "checks",
  "publishing",
];

/** The phases where the agent needs a person: it lost its lease, or it asked something. */
export const needsYou = (phase: Phase) => phase === "stuck" || phase === "waiting";

export const isWorking = (phase: Phase) => WORKING.includes(phase);

/**
 * The agent's phase: its runner's report while it holds a lease, else what the
 * task and change lists say. A lease whose holder went silent or lapsed wins
 * over a report, since the report is then out of date.
 */
export function phaseOf(
  agent: AgentResponse,
  activity: Activity,
  attempt: AttemptActivity | undefined,
  draining: boolean,
): Phase {
  if (agent.disabled_at) return "disabled";
  if (activity.kind === "silent" || activity.kind === "lapsed") return "stuck";
  if (attempt) return attempt.phase;
  // A lease with no runner report: an MCP agent, or a runner that has not reported yet.
  if (activity.kind === "working") return "harness";
  if (activity.kind === "waiting") return "finished";
  return draining ? "draining" : "idle";
}

/** The label under the agent's name: its phase, and the pause asked for while it works. */
export function phaseLabel(phase: Phase, draining: boolean): string {
  return draining && isWorking(phase)
    ? `${PHASE_LABEL[phase]} · pause requested`
    : PHASE_LABEL[phase];
}

export const STEPS = ["Prepare", "Code", "Check", "Publish"] as const;

/** How far along the four steps of an attempt: 0 to 3 for the step under way,
 * 4 once all are done, -1 when no attempt runs. A stuck agent stops at the
 * step its last report named, else at Code. */
export function stepIndex(phase: Phase, attempt: AttemptActivity | undefined): number {
  const at = (live: AttemptActivity["phase"]) =>
    ({ preparing: 0, harness: 1, waiting: 1, checks: 2, publishing: 3, finished: 4 })[live];
  switch (phase) {
    case "preparing":
    case "harness":
    case "waiting":
    case "checks":
    case "publishing":
    case "finished":
      return at(phase);
    case "stuck":
      return attempt ? Math.min(at(attempt.phase), 3) : 1;
    default:
      return -1;
  }
}

/** `31.2k`, `840`, or `—` when nothing was used. */
export function tokens(count: number): string {
  if (count <= 0) return "—";
  if (count < 1000) return String(count);
  return `${(count / 1000).toFixed(1)}k`;
}

/** Colors of a phase's chip: background, text, dot. A working phase takes the agent's tint. */
export function chipColors(phase: Phase, tint: string, soft: string): [string, string, string] {
  switch (phase) {
    case "finished":
      return ["#e1f3f0", "#0a5e56", "#0e8a7e"];
    case "stuck":
      return ["#fdecec", "#b4232a", "#d93036"];
    case "waiting":
      return ["#fdeef4", "#9c1a52", "#d1246e"];
    case "idle":
    case "draining":
    case "disabled":
      return ["#f4f5f7", "#4a4f5c", "#8a8f9c"];
    default:
      return [soft, "#14161b", tint];
  }
}

/** Integrated changes make a level, three per level. */
export const CHANGES_PER_LEVEL = 3;

export type Progress = {
  /** Changes of the agent that were integrated. */
  integrated: number;
  level: number;
  /** Toward the next level, 0 to 100. */
  percent: number;
  rank: string;
};

/** An agent's level, from the changes of its that were integrated. */
export function progressOf(agentId: string, changes: readonly ChangeResponse[]): Progress {
  const integrated = changes.filter(
    (change) => change.proposed_by === agentId && change.status === "integrated",
  ).length;
  const level = 1 + Math.floor(integrated / CHANGES_PER_LEVEL);
  const percent = Math.round(((integrated % CHANGES_PER_LEVEL) / CHANGES_PER_LEVEL) * 100);
  const rank =
    level >= 10 ? "Master" : level >= 7 ? "Artisan" : level >= 4 ? "Journeyman" : "Apprentice";
  return { integrated, level, percent, rank };
}

const WEEK = 7 * 24 * 3600 * 1000;

export type Week = {
  /** Changes proposed in the last 7 days and integrated since. */
  shipped: number;
  /** Of those, the ones whose task took a single attempt. */
  firstTry: number;
  /** Changes of the last 7 days that ended, integrated or not. */
  ended: number;
  /** Of those, the ones that went stale. */
  stale: number;
  /** Tasks not done yet: ready, held, or awaiting review. */
  open: number;
};

const OPEN_TASKS = new Set(["ready", "claimed", "running", "blocked", "change_proposed"]);

/** The last seven days, from the changes proposed in them. */
export function weekOf(
  changes: readonly ChangeResponse[],
  tasks: readonly TaskListItem[],
  now: number,
): Week {
  const recent = changes.filter((change) => now - Date.parse(change.created_at) <= WEEK);
  const attempts = new Map(tasks.map((task) => [task.id, task.attempts]));
  const shipped = recent.filter((change) => change.status === "integrated");
  const ended = recent.filter((change) =>
    ["integrated", "rejected", "stale"].includes(change.status),
  );
  return {
    shipped: shipped.length,
    firstTry: shipped.filter((change) => (attempts.get(change.task_id) ?? 0) <= 1).length,
    ended: ended.length,
    stale: ended.filter((change) => change.status === "stale").length,
    open: tasks.filter((task) => OPEN_TASKS.has(task.status)).length,
  };
}

/** The columns of the task board, in the order work moves through them. */
export type Column = "todo" | "doing" | "review" | "done";

export const COLUMNS: readonly { id: Column; title: string }[] = [
  { id: "todo", title: "To do" },
  { id: "doing", title: "In progress" },
  { id: "review", title: "To review" },
  { id: "done", title: "Done" },
];

/** The board column of a task; a cancelled task is on none. */
export function columnOf(task: TaskListItem): Column | null {
  switch (task.status) {
    case "ready":
    case "blocked":
    case "failed":
      return "todo";
    case "claimed":
    case "running":
      return "doing";
    case "change_proposed":
      return "review";
    case "completed":
      return "done";
    default:
      return null;
  }
}

/** The harnesses a new project's first agents can run, as the runner names them. */
export const HARNESSES = [
  { id: "claude-code", name: "Claude Code", info: "A Claude subscription or an API key" },
  { id: "codex", name: "Codex", info: "A ChatGPT account or an OpenAI key" },
  { id: "opencode", name: "opencode", info: "A local model on your GPU, no per-use cost" },
  { id: "mcp", name: "Another harness", info: "Any tool that speaks MCP" },
] as const;

/** A project name as an agent-name prefix: `marketing-site` for `Marketing Site`. */
export function slugOf(name: string): string {
  return (
    name
      .toLowerCase()
      .trim()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "") || "agent"
  );
}

/** The commands that start a new project's first two agents on the operator's machine.
 * An MCP harness gets one agent, its `.env` and `.mcp.json`, and runs itself. */
export function launchCommand(project: { id: string; name: string }, harness: string): string {
  const slug = slugOf(project.name);
  if (harness === "mcp") {
    return ["magentos login", `magentos agents enroll ${slug} --project-id ${project.id}`].join(
      "\n",
    );
  }
  return [
    "magentos login",
    `magentos agents enroll ${slug} --count 2 --project-id ${project.id} --harness ${harness}`,
    "magentos run",
  ].join("\n");
}

export type Happening = {
  key: number;
  /** The agent that acted, when one did. */
  agentId: string | null;
  who: string;
  text: string;
  at: string;
};

const SAID: Record<string, (title: string) => string> = {
  "tasks.create": (title) => `created “${title}”`,
  "tasks.claim": (title) => `took “${title}”`,
  "tasks.next": (title) => `took “${title}”`,
  "changes.integrate": (title) => `integrated “${title}”`,
  "tasks.release": (title) => `released “${title}”`,
  "changes.propose": (title) => `proposed “${title}”`,
  "changes.approve": (title) => `approved the change of “${title}”`,
  "changes.reject": (title) => `sent back the change of “${title}”`,
};

const taskOf = (entry: ChangeLogEntry): string | null => {
  if (entry.table === "tasks") return entry.record_key;
  const row = entry.after;
  if (row && typeof row === "object" && !Array.isArray(row)) {
    const id = row.task_id ?? row.resource_id;
    if (typeof id === "string") return id;
  }
  return null;
};

/** What just happened in the project, in words: claims, proposals, releases,
 * reviews; renewals and other bookkeeping are left out. Newest first. */
export function happenings(
  commits: readonly ChangeLogCommit[],
  titleOf: (taskId: string) => string | null,
  nameOf: (actor: ChangeLogEntry) => string,
  most: number,
): Happening[] {
  const out: Happening[] = [];
  for (const commit of commits) {
    const entry = commit.entries.find(
      (candidate) => candidate.operation && SAID[candidate.operation],
    );
    const say = entry?.operation ? SAID[entry.operation] : undefined;
    if (!entry || !say) continue;
    const task = commit.entries.map(taskOf).find((id): id is string => id !== null);
    // Another project's commit: the log is the deployment's.
    const title = task ? titleOf(task) : null;
    if (!title) continue;
    out.push({
      key: commit.transaction_id,
      agentId: entry.actor_kind === "agent" ? entry.actor : null,
      who: nameOf(entry),
      text: say(title),
      at: commit.committed_at,
    });
    if (out.length >= most) break;
  }
  return out;
}

export type ModelAccount = {
  key: string;
  harness: string | null;
  model: string | null;
  agents: AgentResponse[];
};

/** The agents grouped by the harness and model they declared: one card per
 * account the Capacity screen can speak of. Disabled agents are left out. */
export function modelAccounts(agents: readonly AgentResponse[]): ModelAccount[] {
  const groups = new Map<string, ModelAccount>();
  for (const agent of agents) {
    if (agent.disabled_at) continue;
    const key = `${agent.harness ?? ""}\u0000${agent.model ?? ""}`;
    const group = groups.get(key) ?? {
      key,
      harness: agent.harness,
      model: agent.model,
      agents: [],
    };
    group.agents.push(agent);
    groups.set(key, group);
  }
  return [...groups.values()].sort((a, b) => b.agents.length - a.agents.length);
}

/** `1.8M`, `48k`, `840`. */
export function compact(count: number): string {
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1)}M`;
  if (count >= 1000) return `${Math.round(count / 1000)}k`;
  return String(Math.round(count));
}

/** The live line of the Atelier's banner. */
export function summary(working: number, stuck: number, toReview: number): string {
  const who =
    working === 0
      ? "No agent is working"
      : `${working} agent${working === 1 ? " is" : "s are"} working`;
  const help = stuck === 0 ? "nobody is stuck" : `${stuck} need${stuck === 1 ? "s" : ""} you`;
  const review =
    toReview === 0
      ? "no change waits for your review"
      : `${toReview} change${toReview === 1 ? " waits" : "s wait"} for your review`;
  return `${who}, ${help}, ${review}.`;
}
