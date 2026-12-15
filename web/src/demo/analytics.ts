/**
 * The demo's analytics service: facts of the last 30 days made up from the
 * demo's own agents, repositories, skills and guardrails, and the metrics of
 * `metrics.toml` computed over them, so Insights, the task tab, Capacity and
 * the inventory show figures with no backend. The facts come from a seeded
 * generator, so they are the same on every load; only the live view moves.
 */
import type { AlertRule } from "@/gen/AlertRule";
import type { Column } from "@/gen/Column";
import type { Condition } from "@/gen/Condition";
import type { Filter } from "@/gen/Filter";
import type { LiveAttempt } from "@/gen/LiveAttempt";
import type { LiveMinute } from "@/gen/LiveMinute";
import type { LiveSnapshot } from "@/gen/LiveSnapshot";
import type { MetricQuery } from "@/gen/MetricQuery";
import type { MetricResult } from "@/gen/MetricResult";
import type { DemoState } from "./data";

const MINUTE = 60_000;
const DAY = 86_400_000;
const DAYS = 30;
const LIVE_EVENT = "io.magentos.analytics.live.v1";
const LIVE_MINUTES = 15;

type Cell = string | number | null;
type Row = Record<string, Cell>;

/** mulberry32: a small seeded generator, so the demo's figures never change between loads. */
function generator(seed: number) {
  let a = seed;
  const next = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  return {
    next,
    between: (low: number, high: number) => low + next() * (high - low),
    pick: <T>(list: readonly T[]): T => list[Math.floor(next() * list.length)] as T,
    /** One of `list`, the heavier more often. */
    weighted: <T>(list: readonly (readonly [T, number])[]): T => {
      const total = list.reduce((sum, [, weight]) => sum + weight, 0);
      let at = next() * total;
      for (const [item, weight] of list) {
        at -= weight;
        if (at < 0) return item;
      }
      return (list[0] as readonly [T, number])[0];
    },
  };
}
type Random = ReturnType<typeof generator>;

type Facts = Record<
  | "attempts"
  | "changes"
  | "usage"
  | "phases"
  | "checks"
  | "skill_deliveries"
  | "guardrail_evaluations"
  | "guardrail_nodes",
  Row[]
>;

/** What a million model tokens cost, by harness: a made-up price list. */
const PRICE_PER_MTOK: Record<string, number> = { "claude-code": 6.5, codex: 4.2, cursor: 5.1 };

/** How likely each harness is to see its change integrated, before the week's trend. */
const SUCCESS: Record<string, number> = { "claude-code": 0.78, codex: 0.68, cursor: 0.6 };

const PHASES: [string, number][] = [
  ["clone", 0.03],
  ["prepare", 0.05],
  ["harness", 0.7],
  ["checks", 0.17],
  ["push", 0.05],
];

const CHECKS: [string, number, number][] = [
  ["cargo test", 0.8, 240],
  ["clippy", 0.93, 90],
  ["fmt", 0.985, 8],
];

/** How likely a leaf of a guardrail's condition holds, by what it tests. */
function leafChance(node: Condition): number {
  switch (node.type) {
    case "actor_kind":
      return 1;
    case "ref_matches":
      return node.pattern.includes("tags") ? 0.05 : 0.35;
    case "path_matches":
      return node.pattern.includes("pem") ? 0 : node.pattern.includes("infra") ? 0.04 : 0.06;
    case "change_size_over":
      return 0.12;
    case "check_status":
      return 0.1;
    default:
      return 0.5;
  }
}

type Judged = { path: string; result: "matched" | "not_matched" | "skipped" };

/** Judges a condition the way the engine does: `all` and `any` stop at the first answer. */
function judge(node: Condition, path: string, random: Random, out: Judged[]): boolean {
  const here: Judged = { path, result: "skipped" };
  out.push(here);
  let held: boolean;
  if (node.type === "all" || node.type === "any") {
    // `any` stops at the first child that holds, `all` at the first that does not.
    const wanted = node.type === "any";
    let decided = false;
    node.of.forEach((child, index) => {
      const childPath = `${path}.of[${index}]`;
      if (decided) skip(child, childPath, out);
      else if (judge(child, childPath, random, out) === wanted) decided = true;
    });
    held = wanted ? decided : !decided;
  } else if (node.type === "not") {
    held = !judge(node.of, `${path}.of`, random, out);
  } else {
    held = random.next() < leafChance(node);
  }
  here.result = held ? "matched" : "not_matched";
  return held;
}

function skip(node: Condition, path: string, out: Judged[]) {
  out.push({ path, result: "skipped" });
  if (node.type === "all" || node.type === "any") {
    node.of.forEach((child, index) => {
      skip(child, `${path}.of[${index}]`, out);
    });
  } else if (node.type === "not") {
    skip(node.of, `${path}.of`, out);
  }
}

/** The facts of the last 30 days, from the demo's state at the time of the first question. */
function generate(state: DemoState, now: number): Facts {
  const random = generator(0x5e1f);
  const facts: Facts = {
    attempts: [],
    changes: [],
    usage: [],
    phases: [],
    checks: [],
    skill_deliveries: [],
    guardrail_evaluations: [],
    guardrail_nodes: [],
  };
  const agents = state.agents;
  const repositories = state.repositories;
  const guardrailSets = Object.entries(state.guardrails).map(([key, set]) => ({
    scope: key.split(":")[0] ?? "",
    scopeId: set.scope_id,
    guardrails: set.document.guardrails,
  }));
  const approvedSkills = state.skills.filter((skill) => skill.status === "approved");

  type Plan = {
    claimed: number;
    task: string;
    agent: (typeof agents)[number];
    repository: (typeof repositories)[number];
    /** `null` while the attempt runs. */
    outcome: string | null;
    createdAt: number;
  };
  const plans: Plan[] = [];

  // Days of ordinary work: busier on weekdays, and better in the last week than in the one before.
  for (let back = DAYS - 1; back >= 0; back -= 1) {
    const day = new Date(now - back * DAY);
    day.setHours(0, 0, 0, 0);
    const weekend = [0, 6].includes(day.getDay());
    const count = Math.round(random.between(weekend ? 1 : 6, weekend ? 4 : 11));
    for (let i = 0; i < count; i += 1) {
      const claimed = day.getTime() + random.between(8, 19) * 3_600_000;
      if (claimed > now - 20 * MINUTE) continue;
      const agent = random.weighted(
        agents.map((candidate, rank) => [candidate, 4 - rank] as const),
      );
      const repository = random.weighted(
        repositories.map(
          (candidate, rank) => [candidate, rank === 0 ? 4 : rank === 1 ? 3 : 1] as const,
        ),
      );
      const trend = back < 7 ? 0.06 : back < 14 ? -0.05 : 0;
      // One agent had a bad week two weeks ago: something for a breakdown to show.
      const slump = agent === agents[1] && back >= 7 && back < 14 ? -0.25 : 0;
      const chance = (SUCCESS[agent.harness ?? ""] ?? 0.65) + trend + slump;
      const draw = random.next();
      const outcome =
        draw < chance
          ? "integrated"
          : draw < chance + (1 - chance) * 0.55
            ? "not_integrated"
            : draw < chance + (1 - chance) * 0.8
              ? "released"
              : "expired";
      plans.push({
        claimed,
        task: `5e1f0000-0000-4000-9000-${plans.length.toString(16).padStart(12, "0")}`,
        agent,
        repository,
        outcome,
        createdAt: claimed - random.between(2, 60) * MINUTE,
      });
    }
  }
  // The attempts of the demo's own tasks, so each task's tab has figures.
  for (const task of state.tasks) {
    const repository = repositories.find((candidate) => candidate.id === task.repository_id);
    if (!repository || task.attempts === 0) continue;
    const created = new Date(task.created_at).getTime();
    for (let n = 0; n < task.attempts; n += 1) {
      const last = n === task.attempts - 1;
      const running = last && ["claimed", "running"].includes(task.status);
      plans.push({
        claimed: Math.min(created + (n + 1) * 12 * MINUTE, now - 25 * MINUTE),
        task: task.id,
        agent: random.pick(agents),
        repository,
        outcome: running
          ? null
          : last && ["completed", "integrated", "review", "in_review"].includes(task.status)
            ? "integrated"
            : random.pick(["not_integrated", "released"]),
        createdAt: created,
      });
    }
  }

  for (const plan of plans) {
    const { agent, repository, outcome, task } = plan;
    const dims = {
      project: state.project.id,
      repository: repository.id,
      agent: agent.id,
      harness: agent.harness,
      model: agent.model,
      task,
    };
    const claimedAt = plan.claimed;
    const duration =
      outcome === null
        ? null
        : Math.round(
            (outcome === "released" ? 0.4 : outcome === "expired" ? 2.4 : 1) *
              random.between(300, 1500) *
              (repository.name === "infrastructure" ? 1.4 : 1),
          );
    const endedAt = duration === null ? null : claimedAt + duration * 1000;
    const toClaim = Math.round(random.between(60, 2400));
    facts.attempts.push({
      ...dims,
      outcome,
      claimed_at: new Date(claimedAt).toISOString(),
      ended_at: endedAt === null ? null : new Date(endedAt).toISOString(),
      duration_seconds: duration,
      time_to_claim_seconds: toClaim,
    });

    if (endedAt === null || duration === null || outcome === null) {
      facts.skill_deliveries.push(...deliveries(plan, null, null));
      continue;
    }
    const at = new Date(endedAt).toISOString();
    facts.skill_deliveries.push(...deliveries(plan, outcome, duration));

    const tokens = Math.round(random.between(120_000, 900_000) * (duration / 900));
    facts.usage.push({
      ...dims,
      at,
      total_tokens: tokens,
      input_tokens: Math.round(tokens * 0.82),
      output_tokens: Math.round(tokens * 0.18),
      cost_usd:
        Math.round(((tokens * (PRICE_PER_MTOK[agent.harness ?? ""] ?? 5)) / 1e6) * 1000) / 1000,
    });

    let phaseStart = claimedAt;
    for (const [phase, share] of PHASES) {
      const seconds = Math.round(duration * share * random.between(0.8, 1.2));
      phaseStart += seconds * 1000;
      facts.phases.push({
        ...dims,
        phase,
        outcome:
          phase === "checks" && outcome === "not_integrated" && random.next() < 0.5
            ? "failed"
            : "succeeded",
        duration_seconds: seconds,
        ended_at: new Date(phaseStart).toISOString(),
      });
    }
    if (outcome === "integrated" || outcome === "not_integrated") {
      for (const [check, passRate, seconds] of CHECKS) {
        facts.checks.push({
          ...dims,
          check,
          outcome:
            random.next() < passRate - (outcome === "not_integrated" ? 0.3 : 0)
              ? "passed"
              : "failed",
          duration_seconds: Math.round(seconds * random.between(0.6, 1.5)),
          ended_at: at,
        });
      }
      facts.changes.push({
        ...dims,
        status: outcome,
        ended_at: new Date(endedAt + random.between(5, 90) * MINUTE).toISOString(),
        lead_seconds: Math.round((endedAt - plan.createdAt) / 1000 + random.between(600, 14_400)),
        integration_seconds: Math.round(random.between(300, 7200)),
      });
      judgements(plan, endedAt, outcome === "integrated");
    }
  }

  /** The skills handed to an attempt: those assigned to its project, repository or agent. */
  function deliveries(plan: Plan, outcome: string | null, duration: number | null): Row[] {
    const age = (now - plan.claimed) / DAY;
    return approvedSkills.flatMap((skill) => {
      const covered = (state.skillAssignments[skill.id] ?? []).some(
        (assignment) =>
          (assignment.scope === "project" && assignment.scope_id === state.project.id) ||
          (assignment.scope === "repository" && assignment.scope_id === plan.repository.id) ||
          (assignment.scope === "agent" && assignment.scope_id === plan.agent.id),
      );
      if (!covered) return [];
      // Older attempts got older versions of a skill that changed since.
      const version = Math.max(1, skill.version - (age > 20 ? 2 : age > 10 ? 1 : 0));
      return [
        {
          skill: skill.name,
          version: String(version),
          project: state.project.id,
          repository: plan.repository.id,
          agent: plan.agent.id,
          task: plan.task,
          outcome,
          duration_seconds: duration,
          delivered_at: new Date(plan.claimed).toISOString(),
        },
      ];
    });
  }

  /** How each guardrail that covers the repository judged the change, at each moment. */
  function judgements(plan: Plan, endedAt: number, integrated: boolean) {
    const moments = integrated ? ["propose", "integrate"] : ["propose"];
    for (const set of guardrailSets) {
      if (set.scope === "repository" && set.scopeId !== plan.repository.id) continue;
      for (const guardrail of set.guardrails) {
        for (const moment of moments) {
          if (!guardrail.moments.includes(moment as never)) continue;
          const judged: Judged[] = [];
          const held = judge(guardrail.when, "when", random, judged);
          const effect = guardrail.then.type;
          const verdict = !held
            ? "allow"
            : effect === "deny"
              ? "deny"
              : effect === "warn"
                ? "warn"
                : "require";
          const evaluatedAt = new Date(
            endedAt + (moment === "integrate" ? 20 * MINUTE : 0),
          ).toISOString();
          const common = {
            project: state.project.id,
            repository: plan.repository.id,
            guardrail: guardrail.name,
            evaluated_at: evaluatedAt,
          };
          facts.guardrail_evaluations.push({ ...common, verdict, moment });
          for (const node of judged) {
            facts.guardrail_nodes.push({ ...common, node: node.path, result: node.result });
          }
        }
      }
    }
  }
  return facts;
}

type Aggregate = "count" | "sum" | "ratio" | number;
type Definition = {
  source: keyof Facts;
  time: string;
  unit: string;
  aggregate: Aggregate;
  column?: string;
  /** For a ratio: the facts that count as good. */
  numerator?: [string, string];
  filters?: [string, string][];
};

/** The built-in metrics the demo answers, as `metrics.toml` defines them. */
const METRICS: Record<string, Definition> = {
  "change.throughput": {
    source: "changes",
    time: "ended_at",
    unit: "count",
    aggregate: "count",
    filters: [["status", "integrated"]],
  },
  "change.lead_time_p50": {
    source: "changes",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "lead_seconds",
    filters: [["status", "integrated"]],
  },
  "change.lead_time_p90": {
    source: "changes",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.9,
    column: "lead_seconds",
    filters: [["status", "integrated"]],
  },
  "change.integration_time_p50": {
    source: "changes",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "integration_seconds",
  },
  "task.time_to_claim_p50": {
    source: "attempts",
    time: "claimed_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "time_to_claim_seconds",
  },
  "attempt.started": { source: "attempts", time: "claimed_at", unit: "count", aggregate: "count" },
  "attempt.ended": { source: "attempts", time: "ended_at", unit: "count", aggregate: "count" },
  "attempt.duration_p50": {
    source: "attempts",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "duration_seconds",
  },
  "attempt.duration_p90": {
    source: "attempts",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.9,
    column: "duration_seconds",
  },
  "attempt.success_rate": {
    source: "attempts",
    time: "ended_at",
    unit: "ratio",
    aggregate: "ratio",
    numerator: ["outcome", "integrated"],
  },
  "phase.duration_p50": {
    source: "phases",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "duration_seconds",
  },
  "check.pass_rate": {
    source: "checks",
    time: "ended_at",
    unit: "ratio",
    aggregate: "ratio",
    numerator: ["outcome", "passed"],
  },
  "check.duration_p50": {
    source: "checks",
    time: "ended_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "duration_seconds",
  },
  "usage.tokens": {
    source: "usage",
    time: "at",
    unit: "tokens",
    aggregate: "sum",
    column: "total_tokens",
  },
  "usage.input_tokens": {
    source: "usage",
    time: "at",
    unit: "tokens",
    aggregate: "sum",
    column: "input_tokens",
  },
  "usage.output_tokens": {
    source: "usage",
    time: "at",
    unit: "tokens",
    aggregate: "sum",
    column: "output_tokens",
  },
  "usage.cost": { source: "usage", time: "at", unit: "usd", aggregate: "sum", column: "cost_usd" },
  "guardrail.evaluations": {
    source: "guardrail_evaluations",
    time: "evaluated_at",
    unit: "count",
    aggregate: "count",
  },
  "guardrail.denials": {
    source: "guardrail_evaluations",
    time: "evaluated_at",
    unit: "count",
    aggregate: "count",
    filters: [["verdict", "deny"]],
  },
  "guardrail.node_matches": {
    source: "guardrail_nodes",
    time: "evaluated_at",
    unit: "count",
    aggregate: "count",
    filters: [["result", "matched"]],
  },
  "guardrail.node_evaluations": {
    source: "guardrail_nodes",
    time: "evaluated_at",
    unit: "count",
    aggregate: "count",
    filters: [["result", "matched|not_matched"]],
  },
  "skill.deliveries": {
    source: "skill_deliveries",
    time: "delivered_at",
    unit: "count",
    aggregate: "count",
  },
  "skill.integrated_deliveries": {
    source: "skill_deliveries",
    time: "delivered_at",
    unit: "count",
    aggregate: "count",
    filters: [["outcome", "integrated"]],
  },
  "skill.attempt_duration_p50": {
    source: "skill_deliveries",
    time: "delivered_at",
    unit: "seconds",
    aggregate: 0.5,
    column: "duration_seconds",
  },
};

const passes = (row: Row, filter: Filter): boolean => {
  const value = row[filter.dimension];
  const found = value !== null && value !== undefined && filter.values.includes(String(value));
  return filter.op === "ne" ? !found : found;
};

function percentile(values: number[], p: number): number | null {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const at = (sorted.length - 1) * p;
  const low = Math.floor(at);
  const high = Math.ceil(at);
  return (
    (sorted[low] as number) + ((sorted[high] as number) - (sorted[low] as number)) * (at - low)
  );
}

function aggregate(definition: Definition, rows: Row[]): number | null {
  const column = definition.column ?? "";
  const numbers = () =>
    rows.flatMap((row) => (typeof row[column] === "number" ? [row[column] as number] : []));
  if (definition.aggregate === "count") return rows.length;
  if (definition.aggregate === "sum") return numbers().reduce((sum, value) => sum + value, 0);
  if (definition.aggregate === "ratio") {
    const [dimension, wanted] = definition.numerator ?? ["", ""];
    return rows.length === 0
      ? null
      : rows.filter((row) => row[dimension] === wanted).length / rows.length;
  }
  return percentile(numbers(), definition.aggregate);
}

export class DemoAnalytics {
  private facts: Facts | null = null;

  constructor(
    private readonly state: DemoState,
    private readonly origin = Date.now(),
  ) {}

  private data(): Facts {
    this.facts ??= generate(this.state, this.origin);
    return this.facts;
  }

  /** `POST /analytics/v1/query`, or `null` when the query names a metric the demo lacks. */
  query(query: MetricQuery): MetricResult | { error: string } {
    const facts = this.data();
    const from = new Date(query.time.from).getTime();
    const to = new Date(query.time.to).getTime();
    const names = query.metrics;
    const unknown = names.find((name) => !METRICS[name]);
    if (unknown) return { error: `unknown metric ${unknown}` };

    const groups = new Map<string, { keys: Cell[]; perMetric: Map<string, Row[]> }>();
    for (const name of names) {
      const definition = METRICS[name] as Definition;
      for (const row of facts[definition.source]) {
        const time = row[definition.time];
        if (typeof time !== "string") continue;
        const at = new Date(time).getTime();
        if (at < from || at >= to) continue;
        if (!query.filters.every((filter) => passes(row, filter))) continue;
        if (
          !(definition.filters ?? []).every(([dimension, values]) =>
            values.split("|").includes(String(row[dimension])),
          )
        )
          continue;
        const keys = query.group_by.map((dimension) => row[dimension] ?? null);
        const id = JSON.stringify(keys);
        const group = groups.get(id) ?? { keys, perMetric: new Map() };
        group.perMetric.set(name, [...(group.perMetric.get(name) ?? []), row]);
        groups.set(id, group);
      }
    }
    if (query.group_by.length === 0 && groups.size === 0) {
      groups.set("[]", { keys: [], perMetric: new Map() });
    }

    const table = [...groups.values()].map((group) => ({
      keys: group.keys,
      values: names.map((name) =>
        aggregate(METRICS[name] as Definition, group.perMetric.get(name) ?? []),
      ),
    }));
    // The biggest first; ties by name, so the order does not move.
    table.sort(
      (a, b) =>
        (b.values[0] ?? -1) - (a.values[0] ?? -1) || String(a.keys).localeCompare(String(b.keys)),
    );
    const limit = query.limit ?? 1000;
    const columns: Column[] = [
      ...query.group_by.map((name) => ({ name, kind: "dimension" as const })),
      ...names.map((name) => ({
        name,
        kind: "metric" as const,
        unit: (METRICS[name] as Definition).unit,
      })),
    ];
    return {
      columns,
      rows: table.slice(0, limit).map((row) => [...row.keys, ...row.values]),
      truncated: table.length > limit,
      freshness: { as_of: new Date().toISOString(), lag_seconds: 0.4 },
    };
  }

  /** `GET /analytics/v1/alerts`: one rule firing, so the console has something to show. */
  alerts(): { rules: AlertRule[] } {
    const defined = new Date(this.origin - 12 * DAY).toISOString();
    const base = {
      version: 1,
      defined_by: "mrn:io.magentos:user:5e1f0000-0000-4000-8000-0000000000aa",
      defined_at: defined,
      project: this.state.project.id,
      filters: [],
    };
    const evaluated_at = new Date().toISOString();
    return {
      rules: [
        {
          ...base,
          name: "attempts.slow",
          description: "The typical attempt takes half as long again as in the past two weeks.",
          condition: {
            kind: "baseline",
            metric: "attempt.duration_p50",
            baseline_days: 14,
            change: 0.5,
          },
          window_minutes: 360,
          state: {
            firing: true,
            since: new Date(Date.now() - 42 * MINUTE).toISOString(),
            value: 0.62,
            evaluated_at,
          },
        },
        {
          ...base,
          name: "attempts.failing",
          description: "Attempts succeed less often than the 70% the team aims for.",
          condition: {
            kind: "burn_rate",
            metric: "attempt.success_rate",
            objective: 0.7,
            factor: 2,
          },
          window_minutes: 1440,
          state: {
            firing: false,
            since: new Date(this.origin - 3 * DAY).toISOString(),
            value: 0.9,
            evaluated_at,
          },
        },
        {
          ...base,
          name: "queue.backlog",
          description: "More than eight tasks wait for an agent.",
          condition: { kind: "threshold", metric: "task.queue_depth_max", above: 8 },
          window_minutes: 60,
          state: {
            firing: false,
            since: new Date(this.origin - 6 * DAY).toISOString(),
            value: 3,
            evaluated_at,
          },
        },
      ] as AlertRule[],
    };
  }

  /** `GET /analytics/v1/live`: what the demo's own tasks are doing now. */
  live(): LiveSnapshot {
    const now = Date.now();
    const { state } = this;
    const claimedAt = (taskId: string, epoch: number) => {
      const key = `${taskId}:${epoch}`;
      const known = this.claims.get(key);
      if (known) return known;
      const at = now - Math.round(3 + (this.claims.size % 4) * 4) * MINUTE;
      this.claims.set(key, at);
      return at;
    };
    const phases = ["clone", "prepare", "harness", "harness", "checks", "push"] as const;
    const running: LiveAttempt[] = state.tasks.flatMap((task) => {
      const lease = state.leases[task.id];
      if (!lease || !["claimed", "running"].includes(task.status)) return [];
      const agent = state.agents.find((candidate) => candidate.id === lease.holder_id);
      const claimed = claimedAt(task.id, lease.epoch);
      const minutes = (now - claimed) / MINUTE;
      const input = Math.round(minutes * 21_000);
      const output = Math.round(minutes * 3_800);
      const price = PRICE_PER_MTOK[lease.holder_harness ?? ""] ?? null;
      return [
        {
          task_id: task.id,
          lease_epoch: lease.epoch,
          project_id: state.project.id,
          repository_id: task.repository_id,
          agent_id: lease.holder_id,
          harness: lease.holder_harness ?? agent?.harness ?? null,
          model: lease.holder_model ?? agent?.model ?? null,
          attempt: task.attempts,
          claimed_at: new Date(claimed).toISOString(),
          last_renewed_at: lease.renewed_at ?? null,
          silent: false,
          phase: phases[Math.min(phases.length - 1, Math.floor(minutes / 3))] ?? "harness",
          phase_started_at: new Date(now - (minutes % 3) * MINUTE).toISOString(),
          input_tokens: input,
          output_tokens: output,
          cost_usd: price === null ? null : Math.round(((input + output) * price) / 1e4) / 100,
        } satisfies LiveAttempt,
      ];
    });
    const waiting = new Map<string, { project_id: string; waiting: number; oldest: string }>();
    for (const task of state.tasks) {
      if (task.status !== "ready" || task.blocked) continue;
      const queue = waiting.get(task.repository_id);
      waiting.set(task.repository_id, {
        project_id: state.project.id,
        waiting: (queue?.waiting ?? 0) + 1,
        oldest: queue && queue.oldest < task.created_at ? queue.oldest : task.created_at,
      });
    }
    const queues = [...waiting.entries()]
      .map(([repository_id, queue]) => ({
        project_id: queue.project_id,
        repository_id,
        waiting: queue.waiting,
        oldest_since: queue.oldest,
      }))
      .sort((a, b) => b.waiting - a.waiting);
    const minute = Math.floor(now / MINUTE);
    const recent: LiveMinute[] = Array.from({ length: LIVE_MINUTES }, (_, index) => {
      const at = minute - (LIVE_MINUTES - 1 - index);
      // A fixed pattern per minute of the clock: lively, and the same for everyone.
      const h = Math.imul(at, 2654435761) >>> 0;
      const claimed = h % 7 === 0 ? 1 : 0;
      const ended = h % 5 === 0 ? 1 : 0;
      return {
        minute: new Date(at * MINUTE).toISOString(),
        claimed,
        ended,
        integrated: ended && h % 2 === 0 ? 1 : 0,
        cost_usd: Math.round((running.length * 0.04 + ended * 0.9) * 100) / 100,
      };
    });
    const firing = this.alerts().rules.filter((rule) => rule.state.firing);
    const busy = running.length;
    return {
      at: new Date(now).toISOString(),
      running,
      running_total: running.length,
      queues,
      waiting_total: queues.reduce((sum, queue) => sum + queue.waiting, 0),
      slots: { hosts: 2, busy, idle: Math.max(0, 6 - busy), stale: 0 },
      recent,
      alerts: firing.map((rule) => ({
        rule: rule.name,
        project_id: rule.project ?? null,
        metric: rule.condition.metric,
        value: rule.state.value ?? null,
        since: rule.state.since ?? null,
      })),
      freshness: { as_of: new Date(now).toISOString(), lag_seconds: 0.4 },
    };
  }

  private readonly claims = new Map<string, number>();

  /** The fake `GET /analytics/v1/live`: a snapshot now, and another every few seconds. */
  liveStream(): Response {
    const encoder = new TextEncoder();
    let timer: ReturnType<typeof setInterval> | null = null;
    const body = new ReadableStream<Uint8Array>({
      start: (controller) => {
        const send = () =>
          controller.enqueue(
            encoder.encode(`event: ${LIVE_EVENT}\ndata: ${JSON.stringify(this.live())}\n\n`),
          );
        send();
        timer = setInterval(send, 5000);
      },
      cancel() {
        if (timer !== null) clearInterval(timer);
      },
    });
    return new Response(body, { headers: { "Content-Type": "text/event-stream" } });
  }
}
