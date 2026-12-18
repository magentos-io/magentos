/**
 * The demo's fake API: `window.fetch` answers `/v1`, `/identity`, and
 * `/analytics` from state kept in memory, so the real console runs with no
 * backend. Mutations change that state and emit a change log commit on the
 * fake stream, which makes the console refresh itself exactly as it does
 * against the real API. A reload starts over.
 */
import type { ChangeDiffResponse } from "@/gen/ChangeDiffResponse";
import type { ChangeLogCommit } from "@/gen/ChangeLogCommit";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { Condition } from "@/gen/Condition";
import type { GuardrailRuleResult } from "@/gen/GuardrailRuleResult";
import { USER_PERMISSIONS } from "@/gen/permissions";
import { DemoAnalytics } from "./analytics";
import { contentHash, type DemoState, seed, uuid } from "./data";
import { CATALOG, DemoKits } from "./kits";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

const failure = (status: number, code: string, message: string) =>
  json({ code, message, retryable: false }, status);

const state: DemoState = seed();
const analytics = new DemoAnalytics(state);
const kits = new DemoKits(state);
let position = 1000;
let transaction = 5000;
const listeners = new Set<(commit: ChangeLogCommit) => void>();

/** Records a write in the change log and tells the open stream. */
function commit(
  table: string,
  recordKey: string,
  change: "insert" | "update" | "delete",
  operation: string,
  after: unknown,
  actor: { kind: "operator" | "agent"; name: string } = { kind: "operator", name: "demo-operator" },
) {
  const at = new Date().toISOString();
  const entry: ChangeLogEntry = {
    id: ++position,
    occurred_at: at,
    transaction_id: ++transaction,
    table,
    record_key: recordKey,
    change,
    resources: [recordKey],
    actor_kind: actor.kind,
    actor: actor.name,
    request_id: null,
    operation,
    before: null,
    after: after as ChangeLogEntry["after"],
    delta: {},
  };
  state.log.unshift(entry);
  const message: ChangeLogCommit = {
    position,
    transaction_id: entry.transaction_id,
    committed_at: at,
    entries: [entry],
  };
  for (const listener of listeners) listener(message);
}

/** The fake `GET /v1/logs/stream`: one SSE body that stays open. */
function logStream(): Response {
  const encoder = new TextEncoder();
  let send: ((commit: ChangeLogCommit) => void) | null = null;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(encoder.encode(`id: ${position}\ndata: {}\n\n`));
      send = (message) => {
        controller.enqueue(
          encoder.encode(
            `id: ${message.position}\nevent: io.magentos.change_log.committed.v1\ndata: ${JSON.stringify(message)}\n\n`,
          ),
        );
      };
      listeners.add(send);
    },
    cancel() {
      if (send) listeners.delete(send);
    },
  });
  return new Response(body, { headers: { "Content-Type": "text/event-stream" } });
}

/** Two fake machines, each running some of the project's agents. */
function runnerHosts() {
  const names: [string, string, number, number][] = [
    ["workstation-lyon", "Apple M4 Max · 64 GB", 38, 52],
    ["build-box-01", "AMD EPYC 32 cores · 128 GB", 71, 66],
  ];
  return names.map(([name, hardware, cpu, memory], index) => {
    const mine = state.agents.filter((_agent, i) => i % 2 === index % 2);
    return {
      id: `5e1f0000-0000-4000-9000-00000000000${index + 1}`,
      owner: { owner_type: "project", owner_id: state.project.id },
      name,
      hardware: { machine: hardware },
      capacity: { cpu: "16", memory: "64GiB" },
      software: { runner: "demo" },
      offer: {},
      agents: mine.map((agent) => agent.id),
      registered_at: new Date(Date.now() - 86_400_000).toISOString(),
      reported_at: new Date().toISOString(),
      availability: {
        reported_at: new Date().toISOString(),
        slots: mine.map((agent) => ({ agent_id: agent.id, task_id: null, busy_until: null })),
        free_capacity: {
          cpu: `${16 - Math.round(cpu / 8)}`,
          memory: `${Math.round(64 - memory / 2)}GiB`,
        },
        warm_repositories: state.repositories.slice(0, 1).map((repo) => repo.id),
        load: { cpu_percent: cpu, memory_percent: memory },
      },
    };
  });
}

const SHA = () =>
  Array.from({ length: 40 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");

function lease(task: DemoState["tasks"][number]) {
  return state.leases[task.id] ?? null;
}

const listItem = (task: DemoState["tasks"][number]) => ({ ...task, lease: lease(task) });

function release(taskId: string, status: string) {
  const task = state.tasks.find((candidate) => candidate.id === taskId);
  if (!task) return null;
  task.status = status;
  task.version += 1;
  commit("tasks", task.id, "update", "task.release", task);
  return task;
}

/**
 * What goes wrong, by the order in which the pretend agents claim tasks, so
 * that every visit tells the same story: the inbox has a worker gone quiet,
 * one that lost its lease, a change refused by its checks, and a failure.
 */
type Fate = "silent" | "stuck" | "checks" | "failed";
const FATES: Record<number, Fate> = { 2: "silent", 3: "stuck", 4: "checks", 5: "failed" };
let claims = 0;
const fates = new Map<string, Fate>();
/** Tasks whose worker stopped: nothing moves them but the operator. */
const stalled = new Set<string>();

/** The pretend agents: a queued task is claimed, worked, proposed, and checked. */
export function simulate() {
  const queued = state.tasks.find((task) => task.status === "ready");
  const idle = state.agents.find(
    (agent) =>
      !agent.disabled_at &&
      !state.tasks.some(
        (task) =>
          state.leases[task.id]?.holder_id === agent.id &&
          ["claimed", "running"].includes(task.status),
      ),
  );
  if (queued && idle) {
    queued.status = "claimed";
    queued.attempts += 1;
    queued.version += 1;
    const previous = state.leases[queued.id]?.epoch ?? 0;
    state.leases[queued.id] = {
      holder_id: idle.id,
      epoch: previous + 1,
      expires_at: new Date(Date.now() + 10 * 60_000).toISOString(),
      holder_harness: idle.harness,
      holder_model: idle.model,
      renewed_at: new Date().toISOString(),
    };
    claims += 1;
    const fate = FATES[claims];
    if (fate) fates.set(queued.id, fate);
    commit("leases", queued.id, "insert", "task.claim", state.leases[queued.id], {
      kind: "agent",
      name: idle.name,
    });
    commit("tasks", queued.id, "update", "task.claim", queued, { kind: "agent", name: idle.name });
    return;
  }
  const claimed = state.tasks.find((task) => task.status === "claimed");
  if (claimed) {
    claimed.status = "running";
    commit("tasks", claimed.id, "update", "task.start", claimed, { kind: "agent", name: "runner" });
    return;
  }
  const running = state.tasks.find(
    (task) => task.status === "running" && task.kind === "work" && !stalled.has(task.id),
  );
  if (running) {
    const held = state.leases[running.id];
    const fate = fates.get(running.id);
    if (held && (fate === "silent" || fate === "stuck")) {
      // Silent: renewed 9.5 of 10 minutes ago, so it is overdue to renew. Stuck: already expired.
      const now = Date.now();
      held.renewed_at = new Date(now - (fate === "silent" ? 570_000 : 720_000)).toISOString();
      held.expires_at = new Date(now + (fate === "silent" ? 30_000 : -120_000)).toISOString();
      stalled.add(running.id);
      commit("leases", running.id, "update", "task.renew", held, { kind: "agent", name: "runner" });
      return;
    }
    if (fate === "failed") {
      running.status = "failed";
      running.version += 1;
      fates.delete(running.id);
      commit("tasks", running.id, "update", "task.fail", running, {
        kind: "agent",
        name: "runner",
      });
      return;
    }
    if (held) held.renewed_at = new Date().toISOString();
    if (Math.random() < 0.5) {
      commit("leases", running.id, "update", "task.renew", held, { kind: "agent", name: "runner" });
      return;
    }
    const change = {
      id: uuid(),
      mrn: "",
      task_id: running.id,
      proposed_by: held?.holder_id ?? state.agents[0]?.id ?? "",
      lease_epoch: held?.epoch ?? 1,
      agent_harness: held?.holder_harness ?? null,
      agent_model: held?.holder_model ?? null,
      base_sha: running.base_sha,
      result_sha: SHA(),
      branch: `magentos/${running.id.slice(-6)}`,
      status: "validating",
      version: 1,
      created_at: new Date().toISOString(),
    };
    change.mrn = `mrn:io.magentos:change:${change.id}`;
    state.changes.push(change);
    state.integrations[change.id] = {
      change_id: change.id,
      status: "validating",
      pull_request: null,
      checks: [
        {
          name: "cargo test",
          commit_sha: change.result_sha,
          app_slug: "ci",
          status: "in_progress",
          conclusion: null,
          completed_at: null,
          observed_at: new Date().toISOString(),
        },
        {
          name: "clippy",
          commit_sha: change.result_sha,
          app_slug: "ci",
          status: "in_progress",
          conclusion: null,
          completed_at: null,
          observed_at: new Date().toISOString(),
        },
      ],
      reviews: [],
      required_approvals: 1,
      merge_method: "squash",
      merge_sha: null,
      outcome: null,
    };
    state.diffs[change.id] = state.diffs[state.changes[0]?.id ?? ""] as ChangeDiffResponse;
    running.status = "change_proposed";
    commit("changes", change.id, "insert", "change.propose", change, {
      kind: "agent",
      name: change.proposed_by,
    });
    commit("tasks", running.id, "update", "change.propose", running, {
      kind: "agent",
      name: "runner",
    });
    return;
  }
  const validating = state.changes.find((change) => change.status === "validating");
  if (validating) {
    const integration = state.integrations[validating.id];
    if (!integration) return;
    const task = state.tasks.find((candidate) => candidate.id === validating.task_id);
    if (task && fates.get(task.id) === "checks") {
      fates.delete(task.id);
      const [first] = integration.checks;
      if (first) {
        first.status = "completed";
        first.conclusion = "failure";
        first.completed_at = new Date().toISOString();
      }
      validating.status = "rejected";
      integration.status = "rejected";
      task.status = "blocked";
      task.version += 1;
      commit("change_checks", validating.id, "update", "change.checks", integration, {
        kind: "agent",
        name: "ci",
      });
      commit("changes", validating.id, "update", "change.rejected", validating);
      commit("tasks", task.id, "update", "task.block", task, { kind: "agent", name: "ci" });
      return;
    }
    for (const check of integration.checks) {
      check.status = "completed";
      check.conclusion = "success";
      check.completed_at = new Date().toISOString();
    }
    validating.status = "validated";
    integration.status = "validated";
    commit("change_checks", validating.id, "update", "change.checks", integration, {
      kind: "agent",
      name: "ci",
    });
    commit("changes", validating.id, "update", "change.validated", validating);
  }
}

let timer: ReturnType<typeof setInterval> | null = null;
export function startSimulation() {
  if (timer === null) timer = setInterval(simulate, 4500);
}

type Params = URLSearchParams;
type Handler = (
  match: [string, string, string, string],
  query: Params,
  // biome-ignore lint/suspicious/noExplicitAny: request bodies are whatever the console sends
  body: any,
) => Response | unknown;

// biome-ignore lint/suspicious/noExplicitAny: request bodies are whatever the console sends
function createTask(body: any) {
  const task = {
    id: uuid(),
    mrn: "",
    repository_id: body.repository_id,
    title: body.title,
    description: body.description ?? "",
    priority: body.priority ?? 0,
    base_sha: body.base_sha,
    status: "ready",
    version: 1,
    created_at: new Date().toISOString(),
    attempts: 0,
    max_attempts: 3,
    kind: body.kind ?? "work",
    ...(body.assigned_agent_id ? { assigned_agent_id: body.assigned_agent_id } : {}),
  };
  task.mrn = `mrn:io.magentos:task:${task.id}`;
  state.tasks.push(task);
  commit("tasks", task.id, "insert", "task.create", task);
  return task;
}

const skillName = (body: string, fallback: string) =>
  /^name:\s*(.+)$/m.exec(body)?.[1]?.trim() ?? fallback;
const skillDescription = (body: string) => /^description:\s*(.+)$/m.exec(body)?.[1]?.trim() ?? "";

/** What the scan says of a skill: a curl piped to a shell blocks approval. */
function scanSkill(body: string) {
  return body.split("\n").flatMap((text, index) => {
    const line = index + 1;
    if (/curl[^|]*\|\s*(ba)?sh/.test(text))
      return [{ severity: "block", message: "Pipes a download into a shell.", line }];
    if (/\bsudo\b/.test(text))
      return [{ severity: "warn", message: "Asks for elevated rights.", line }];
    return [];
  });
}

type Facts = {
  ref: string;
  paths: string[];
  lines: number;
  actor: string;
  checks: Record<string, string>;
};

/** Evaluates one condition tree, recording every node as the real engine does. */
function judge(
  condition: Condition,
  facts: Facts,
  path: string,
  nodes: GuardrailRuleResult["nodes"],
): boolean {
  const glob = (pattern: string, value: string) =>
    new RegExp(
      `^${pattern
        .replace(/[.+^${}()|[\]\\]/g, "\\$&")
        .replace(/\*\*/g, "@@GLOBSTAR@@")
        .replace(/\*/g, "[^/]*")
        .replace(/@@GLOBSTAR@@/g, ".*")}$`,
    ).test(value);
  let held: boolean;
  switch (condition.type) {
    case "all":
      held = condition.of.map((c, i) => judge(c, facts, `${path}.of[${i}]`, nodes)).every(Boolean);
      break;
    case "any":
      held = condition.of.map((c, i) => judge(c, facts, `${path}.of[${i}]`, nodes)).some(Boolean);
      break;
    case "not":
      held = !judge(condition.of, facts, `${path}.of`, nodes);
      break;
    case "ref_matches":
      held = glob(condition.pattern, facts.ref);
      break;
    case "path_matches":
      held = facts.paths.some((p) => glob(condition.pattern, p));
      break;
    case "change_size_over":
      held =
        (condition.lines != null && facts.lines > condition.lines) ||
        (condition.files != null && facts.paths.length > condition.files);
      break;
    case "actor_kind":
      held = facts.actor === condition.is;
      break;
    case "check_status":
      held = (facts.checks[condition.name] ?? "missing") === condition.is;
      break;
  }
  nodes.push({ path, kind: condition.type, result: held ? "matched" : "not_matched" });
  return held;
}

function guardrailVerdict(
  rules: {
    name: string;
    applied: boolean;
    effect: string;
    approvals?: number;
    humans?: number;
    agents?: number;
    check?: string;
  }[],
) {
  const hit = rules.filter((r) => r.applied);
  const deny = hit.filter((r) => r.effect === "deny");
  if (deny.length) return { type: "deny", guardrails: deny.map((r) => r.name) };
  const approvals = Math.max(0, ...hit.map((r) => r.approvals ?? 0));
  const humans = Math.max(0, ...hit.map((r) => r.humans ?? 0));
  const agents = Math.max(0, ...hit.map((r) => r.agents ?? 0));
  const checks = hit.flatMap((r) => (r.check ? [r.check] : []));
  if (approvals || humans || agents || checks.length) {
    return { type: "require", approvals, humans, agents, checks };
  }
  const warn = hit.filter((r) => r.effect === "warn");
  if (warn.length) return { type: "warn", guardrails: warn.map((r) => r.name) };
  return { type: "allow" };
}

const routes: [string, RegExp, Handler][] = [
  ["GET", /^\/v1\/me$/, () => state.me],
  ["GET", /^\/v1\/organizations$/, () => ({ organizations: [state.organization] })],
  ["GET", /^\/v1\/projects$/, () => ({ projects: [state.project, ...state.otherProjects] })],
  ["GET", /^\/v1\/repositories$/, () => ({ repositories: state.repositories })],
  ["GET", /^\/v1\/projects\/[^/]+\/agents$/, () => ({ agents: state.agents })],
  // Instructions: the demo keeps none; the screens read an empty inventory.
  ["GET", /^\/v1\/organizations\/[^/]+\/instructions$/, () => ({ instructions: [] })],
  [
    "GET",
    /^\/v1\/instructions\/effective$/,
    () => ({ entries: [], rendered_bytes: 0, limit_bytes: 32 * 1024 }),
  ],
  [
    "GET",
    /^\/v1\/organizations\/[^/]+\/skills$/,
    () => ({ skills: [...state.skills].sort((a, b) => a.name.localeCompare(b.name)) }),
  ],
  [
    "POST",
    /^\/v1\/organizations\/[^/]+\/skills$/,
    (_m, _q, body) => {
      if (state.skills.some((s) => s.name === body.name))
        return failure(409, "CONFLICT", "a skill of that name exists");
      const now = new Date().toISOString();
      const skill = {
        id: uuid(),
        organization_id: state.organization.id,
        name: body.name,
        description: skillDescription(body.body),
        body: body.body,
        version: 1,
        content_hash: contentHash(body.body),
        status: "draft" as const,
        source: null,
        approved_by: null,
        created_at: now,
        updated_at: now,
      };
      state.skills.push(skill);
      state.skillAssignments[skill.id] = [];
      commit("skills", skill.id, "insert", "skill.create", { ...skill, body: undefined });
      return skill;
    },
  ],
  [
    "POST",
    /^\/v1\/organizations\/[^/]+\/skills\/import$/,
    () =>
      failure(400, "VALIDATION", "importing needs a Git connection, which the demo has none of"),
  ],
  [
    "PUT",
    /^\/v1\/skills\/([^/]+)$/,
    (m, _q, body) => {
      const skill = state.skills.find((s) => s.id === m[1]);
      if (!skill) return failure(404, "NOT_FOUND", "no such skill");
      Object.assign(skill, {
        body: body.body,
        description: skillDescription(body.body) || skill.description,
        name: skillName(body.body, skill.name),
        content_hash: contentHash(body.body),
        version: skill.version + 1,
        status: "draft",
        approved_by: null,
        updated_at: new Date().toISOString(),
      });
      commit("skills", skill.id, "update", "skill.update", { ...skill, body: undefined });
      return skill;
    },
  ],
  [
    "DELETE",
    /^\/v1\/skills\/([^/]+)$/,
    (m) => {
      const index = state.skills.findIndex((s) => s.id === m[1]);
      if (index < 0) return failure(404, "NOT_FOUND", "no such skill");
      const [gone] = state.skills.splice(index, 1);
      delete state.skillAssignments[m[1] ?? ""];
      commit("skills", m[1] ?? "", "delete", "skill.delete", { id: gone?.id });
      return {};
    },
  ],
  [
    "POST",
    /^\/v1\/skills\/([^/]+)\/approve$/,
    (m, _q, body) => {
      const skill = state.skills.find((s) => s.id === m[1]);
      if (!skill) return failure(404, "NOT_FOUND", "no such skill");
      if (body.content_hash !== skill.content_hash)
        return failure(409, "CONFLICT", "the text changed since you read it");
      if (scanSkill(skill.body).some((f) => f.severity === "block"))
        return failure(422, "SKILL_BLOCKED", "the scan blocks this skill");
      skill.status = "approved";
      skill.updated_at = new Date().toISOString();
      commit("skills", skill.id, "update", "skill.approve", { ...skill, body: undefined });
      return skill;
    },
  ],
  [
    "GET",
    /^\/v1\/skills\/([^/]+)\/scan$/,
    (m) => ({ findings: scanSkill(state.skills.find((s) => s.id === m[1])?.body ?? "") }),
  ],
  [
    "GET",
    /^\/v1\/skills\/([^/]+)\/assignments$/,
    (m) => ({ assignments: state.skillAssignments[m[1] ?? ""] ?? [] }),
  ],
  [
    "POST",
    /^\/v1\/skills\/([^/]+)\/assignments$/,
    (m, _q, body) => {
      const list = state.skillAssignments[m[1] ?? ""] ?? [];
      state.skillAssignments[m[1] ?? ""] = list;
      if (!list.some((a) => a.scope === body.scope && a.scope_id === body.scope_id))
        list.push({ scope: body.scope, scope_id: body.scope_id });
      commit("skill_assignments", m[1] ?? "", "insert", "skill.assign", body);
      return body;
    },
  ],
  [
    "DELETE",
    /^\/v1\/skills\/([^/]+)\/assignments\/([^/]+)\/([^/]+)$/,
    (m) => {
      const id = m[1] ?? "";
      state.skillAssignments[id] = (state.skillAssignments[id] ?? []).filter(
        (a) => !(a.scope === m[2] && a.scope_id === m[3]),
      );
      commit("skill_assignments", id, "delete", "skill.unassign", { scope: m[2], scope_id: m[3] });
      return {};
    },
  ],
  [
    "POST",
    /^\/v1\/guardrails\/validate$/,
    (_m, _q, body) => {
      // The API takes the document as text, JSON or YAML; the demo reads JSON.
      let document = body.document;
      if (typeof document === "string") {
        try {
          document = JSON.parse(document);
        } catch {
          document = null;
        }
      }
      const valid = Array.isArray(document?.guardrails);
      return {
        valid,
        error: valid ? null : "the document needs a `guardrails` list",
        document: valid ? document : null,
        warnings: [],
      };
    },
  ],
  [
    "POST",
    /^\/v1\/guardrails\/simulate$/,
    (_m, _q, body) => {
      const stored = state.guardrails[`${body.scope}:${body.scope_id}`]?.document.guardrails ?? [];
      const inherited =
        body.scope === "organization"
          ? []
          : (state.guardrails[`organization:${state.organization.id}`]?.document.guardrails ?? []);
      const set = body.draft?.guardrails ?? [...inherited, ...stored];
      const facts: Facts = {
        ref: body.target_ref,
        paths: body.paths,
        lines: body.lines_changed,
        actor: body.actor,
        checks: body.checks ?? {},
      };
      const evaluated = set.map((rule: (typeof set)[number]) => {
        const nodes: GuardrailRuleResult["nodes"] = [];
        const on = rule.moments.includes(body.moment);
        const applied = on && judge(rule.when, facts, "when", nodes);
        return {
          result: { name: rule.name, evaluated: on, applied, nodes: on ? nodes : [] },
          applied,
          effect: rule.then.type,
          approvals: rule.then.type === "require_approval" ? rule.then.approvals : undefined,
          humans: rule.then.type === "require_approval" ? rule.then.humans : undefined,
          agents: rule.then.type === "require_approval" ? rule.then.agents : undefined,
          check: rule.then.type === "require_check" ? rule.then.name : undefined,
          name: rule.name,
        };
      });
      return {
        verdict: guardrailVerdict(evaluated),
        rules: evaluated.map((e: { result: unknown }) => e.result),
      };
    },
  ],
  [
    "GET",
    /^\/v1\/guardrails\/([^/]+)\/([^/]+)$/,
    (m) =>
      state.guardrails[`${m[1]}:${m[2]}`] ?? {
        scope: m[1],
        scope_id: m[2],
        version: 0,
        document: { guardrails: [] },
        defined_by: null,
        defined_at: null,
      },
  ],
  [
    "PUT",
    /^\/v1\/guardrails\/([^/]+)\/([^/]+)$/,
    (m, _q, body) => {
      const key = `${m[1]}:${m[2]}`;
      const set = {
        scope: m[1],
        scope_id: m[2],
        version: (state.guardrails[key]?.version ?? 0) + 1,
        document: { guardrails: body.guardrails },
        defined_by: null,
        defined_at: new Date().toISOString(),
      };
      state.guardrails[key] = set as never;
      commit("guardrail_sets", key, "update", "guardrail.set", set);
      return set;
    },
  ],
  [
    "GET",
    /^\/v1\/tasks$/,
    (_m, q) => {
      const tasks = state.tasks.filter((t) => !q.get("status") || t.status === q.get("status"));
      return { tasks: tasks.map(listItem), next_after: null };
    },
  ],
  [
    "GET",
    /^\/v1\/tasks\/([^/]+)$/,
    (m) => {
      const task = state.tasks.find((t) => t.id === m[1]);
      if (!task) return failure(404, "NOT_FOUND", "no such task");
      const repository =
        state.repositories.find((r) => r.id === task.repository_id) ?? state.repositories[0];
      if (!repository) return failure(404, "NOT_FOUND", "no such repository");
      return {
        ...task,
        project_id: state.project.id,
        owner: state.project.owner,
        repository: {
          id: repository.id,
          git_remote_url: repository.git_remote_url,
          default_ref: repository.default_ref,
          connection_id: repository.connection_id,
        },
        lease: lease(task),
        external_link: null,
        history: state.changes
          .filter((c) => c.task_id === task.id)
          .map((c) => ({
            change_id: c.id,
            lease_epoch: c.lease_epoch,
            agent_model: c.agent_model,
            branch: c.branch,
            result_sha: c.result_sha,
            status: c.status,
            created_at: c.created_at,
            outcome: null,
            failed_checks: [],
            rejection_notes: [],
          })),
        requirements: {},
        reservation: null,
      };
    },
  ],
  ["POST", /^\/v1\/tasks$/, (_m, _q, body) => createTask(body)],
  [
    "PATCH",
    /^\/v1\/tasks\/([^/]+)$/,
    (m, _q, body) => {
      const task = state.tasks.find((t) => t.id === m[1]);
      if (!task) return failure(404, "NOT_FOUND", "no such task");
      Object.assign(task, body, { version: task.version + 1 });
      commit("tasks", task.id, "update", "task.update", task);
      return task;
    },
  ],
  [
    "DELETE",
    /^\/v1\/tasks\/([^/]+)$/,
    (m) => {
      state.tasks = state.tasks.filter((t) => t.id !== m[1]);
      commit("tasks", m[1], "delete", "task.delete", null);
      return { deleted: 1 };
    },
  ],
  ["POST", /^\/v1\/tasks\/([^/]+)\/release$/, (m) => release(m[1], "ready")],
  [
    "POST",
    /^\/v1\/tasks\/([^/]+)\/requeue$/,
    (m, _q, body) => {
      const task = release(m[1], "ready");
      if (task) task.max_attempts += body?.extra_attempts ?? 1;
      return task;
    },
  ],
  [
    "POST",
    /^\/v1\/tasks\/([^/]+)\/messages$/,
    (m, _q, body) => {
      state.messages.push({ task_id: m[1], body: body.body, at: new Date().toISOString() });
      return {};
    },
  ],
  [
    "GET",
    /^\/v1\/tasks\/([^/]+)\/messages$/,
    (m) => ({
      messages: state.messages.filter((x) => x.task_id === m[1]),
    }),
  ],
  ["GET", /^\/v1\/tasks\/([^/]+)\/proposals$/, () => ({ proposals: [] })],
  [
    "GET",
    /^\/v1\/changes$/,
    (_m, q) => ({
      changes: state.changes.filter((c) => !q.get("task_id") || c.task_id === q.get("task_id")),
    }),
  ],
  [
    "GET",
    /^\/v1\/changes\/([^/]+)\/integration$/,
    (m) => state.integrations[m[1]] ?? failure(404, "NOT_FOUND", "no such change"),
  ],
  // The demo's projects ask nothing of agents before a change integrates.
  [
    "GET",
    /^\/v1\/changes\/([^/]+)\/verification$/,
    () => ({
      settings: {
        agent_reviewers: 0,
        quorum: 0,
        human_approvals: 1,
        tests: false,
        container_required: false,
      },
      state: "passed",
      missing: [],
      findings: [],
      tests: [],
      reviews: [],
    }),
  ],
  // What deleting a task takes with it: the task alone, its leases and changes
  // are counted by the dialog.
  [
    "GET",
    /^\/v1\/tree\/task\/([^/]+)$/,
    (m) => {
      const task = state.tasks.find((t) => t.id === m[1]);
      if (!task) return failure(404, "NOT_FOUND", "no such task");
      return { root: { resource: "task", id: task.id, name: task.title, children: [] } };
    },
  ],
  [
    "GET",
    /^\/v1\/changes\/([^/]+)\/diff$/,
    (m) => state.diffs[m[1]] ?? failure(404, "NOT_FOUND", "no such change"),
  ],
  [
    "POST",
    /^\/v1\/changes\/([^/]+)\/(approve|reject)$/,
    (m, _q, body) => {
      const change = state.changes.find((c) => c.id === m[1]);
      const integration = state.integrations[m[1]];
      if (!change || !integration) return failure(404, "NOT_FOUND", "no such change");
      integration.reviews.push({
        verdict: m[2] === "approve" ? "approved" : "rejected",
        user_id: null,
        note: body?.note ?? null,
        created_at: new Date().toISOString(),
      });
      const task = state.tasks.find((t) => t.id === change.task_id);
      if (m[2] === "approve") {
        change.status = "integrated";
        integration.status = "integrated";
        integration.outcome = "merged";
        integration.merge_sha = SHA();
        integration.pull_request = {
          number: 100 + state.changes.indexOf(change),
          url: "https://example.com/pull",
          target_branch: "main",
        };
        if (task) task.status = "completed";
      } else {
        change.status = "rejected";
        integration.status = "rejected";
        if (task) task.status = "ready";
      }
      change.version += 1;
      commit("changes", change.id, "update", `change.${m[2]}`, change);
      if (task) commit("tasks", task.id, "update", `change.${m[2]}`, task);
      return change;
    },
  ],
  ["GET", /^\/v1\/tags\/[^/]+\/([^/]+)$/, (m) => ({ tags: state.tags[m[1]] ?? [] })],
  ["GET", /^\/v1\/runner-hosts$/, () => ({ hosts: runnerHosts() })],
  ["GET", /^\/v1\/projects\/[^/]+\/placement-policy$/, () => state.placement],
  [
    "PUT",
    /^\/v1\/projects\/[^/]+\/placement-policy$/,
    (_m, _q, body) => {
      state.placement = {
        ...state.placement,
        version: state.placement.version + 1,
        policy: body,
        defined_at: new Date().toISOString(),
      };
      commit("placement_policies", state.project.id, "update", "placement.set", state.placement);
      return state.placement;
    },
  ],
  [
    "POST",
    /^\/v1\/projects\/[^/]+\/placement\/simulate$/,
    () => {
      const waiting = state.tasks.filter((t) => t.status === "ready").map((t) => t.id);
      return { policy_version: state.placement.version, placements: [], waiting, estimated: false };
    },
  ],
  ["GET", /^\/v1\/agent-drains$/, () => ({ agents: [] })],
  ["GET", /^\/v1\/connections$/, () => ({ connections: [] })],
  ["GET", /^\/v1\/dead-letters$/, () => ({ dead_letters: state.deadLetters })],
  [
    "POST",
    /^\/v1\/dead-letters\/([^/]+)\/retry$/,
    (m) => {
      state.deadLetters = state.deadLetters.filter((d) => d.id !== m[1]);
      return {};
    },
  ],
  [
    "POST",
    /^\/v1\/agents\/([^/]+)\/disable$/,
    (m) => {
      const agent = state.agents.find((a) => a.id === m[1]);
      if (agent) agent.disabled_at = new Date().toISOString();
      commit("agents", m[1], "update", "agent.disable", agent);
      return agent;
    },
  ],
  ["GET", /^\/v1\/kits\/catalog$/, () => CATALOG],
  [
    "GET",
    /^\/v1\/kits\/layers$/,
    (_m, q) =>
      kits.layersFor({
        scope: q.get("scope") as "project",
        id: q.get("id"),
      }),
  ],
  ["GET", /^\/v1\/kits\/images$/, () => ({ images: kits.images })],
  ["PUT", /^\/v1\/kits\/settings$/, (_m, _q, body) => kits.putSettings(body)],
  ["POST", /^\/v1\/kits\/images$/, (_m, _q, body) => kits.requestImage(body)],
  ["GET", /^\/v1\/access\/capabilities$/, () => kits.capabilities()],
  ["GET", /^\/v1\/access\/grants$/, () => ({ grants: kits.grants })],
  [
    "DELETE",
    /^\/v1\/access\/grants\/([^/]+)$/,
    (m) => {
      kits.grants = kits.grants.filter((g) => g.id !== m[1]);
      return {};
    },
  ],
  [
    "GET",
    /^\/v1\/access\/requests$/,
    (_m, q) => ({
      requests: kits.requests.filter((r) => r.status === (q.get("status") ?? "pending")),
    }),
  ],
  ["POST", /^\/v1\/access\/requests\/([^/]+)\/answer$/, (m, _q, body) => kits.answer(m[1], body)],
  [
    "GET",
    /^\/v1\/access\/delegation$/,
    (_m, q) => kits.delegationFor({ scope: q.get("scope") as "project", id: q.get("id") }),
  ],
  ["PUT", /^\/v1\/access\/delegation$/, (_m, _q, body) => kits.setDelegation(body)],
  ["GET", /^\/v1\/logs(\/.*)?$/, () => ({ entries: state.log.slice(0, 100), next_before: null })],
  ["GET", /^\/v1\/[a-z]+\/[^/]+\/secrets$/, () => ({ secrets: [] })],
  ["GET", /^\/v1\/groups$/, () => ({ groups: [] })],
  [
    "GET",
    /^\/v1\/roles$/,
    () => ({
      roles: (["viewer", "member", "admin", "owner"] as const).map((name, tier) => ({
        role: name,
        name,
        description: `Predefined, tier ${tier + 1} of 4.`,
        permissions: USER_PERMISSIONS.slice(0, 2 + tier * 2),
        predefined: true,
        created_at: null,
      })),
    }),
  ],
  ["GET", /^\/v1\/role-bindings$/, () => ({ bindings: [] })],
  ["GET", /^\/v1\/users$/, () => ({ users: [] })],
  ["GET", /^\/identity\/v1\/.*/, () => ({ users: [], accounts: [], tokens: [] })],
  ["GET", /^\/analytics\/v1\/alerts$/, () => analytics.alerts()],
  ["GET", /^\/analytics\/v1\/live$/, () => analytics.liveStream()],
  [
    "POST",
    /^\/analytics\/v1\/query$/,
    (_m, _q, body) => {
      const answer = analytics.query(body);
      return "error" in answer ? failure(400, "INVALID_QUERY", answer.error) : answer;
    },
  ],
];

/** Routes `fetch` calls for the API to the fake, and the rest to the network. */
export function installMockApi() {
  const real = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const url = new URL(
      typeof input === "string" || input instanceof URL ? String(input) : input.url,
      location.href,
    );
    const path = url.pathname;
    if (!/^\/(v1|identity|analytics)\//.test(path)) return real(input, init);
    await new Promise((resolve) => setTimeout(resolve, 60 + Math.random() * 120));
    if (path === "/v1/logs/stream") return logStream();
    const method = (init?.method ?? "GET").toUpperCase();
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    for (const [verb, pattern, handler] of routes) {
      if (verb !== method) continue;
      const match = path.match(pattern);
      if (!match) continue;
      const groups = Array.from(match, (part) => part ?? "") as [string, string, string, string];
      const result = handler(groups, url.searchParams, body);
      return result instanceof Response ? result : json(result);
    }
    // Anything the demo does not model answers like an empty list.
    return json(
      method === "GET"
        ? {
            tokens: [],
            accounts: [],
            users: [],
            groups: [],
            members: [],
            secrets: [],
            connections: [],
            tags: [],
            messages: [],
            proposals: [],
            entries: [],
          }
        : {},
    );
  };
  startSimulation();
}
