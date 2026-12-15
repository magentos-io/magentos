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
import { type DemoState, seed, uuid } from "./data";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

const failure = (status: number, code: string, message: string) =>
  json({ code, message, retryable: false }, status);

const state: DemoState = seed();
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

/** The pretend agents: a queued task is claimed, worked, proposed, and checked. */
function simulate() {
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
  const running = state.tasks.find((task) => task.status === "running" && task.kind === "work");
  if (running) {
    const held = state.leases[running.id];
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
// biome-ignore lint/suspicious/noExplicitAny: request bodies are whatever the console sends
type Handler = (match: [string, string, string], query: Params, body: any) => Response | unknown;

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

const routes: [string, RegExp, Handler][] = [
  ["GET", /^\/v1\/me$/, () => state.me],
  ["GET", /^\/v1\/organizations$/, () => ({ organizations: [state.organization] })],
  ["GET", /^\/v1\/projects$/, () => ({ projects: [state.project] })],
  ["GET", /^\/v1\/repositories$/, () => ({ repositories: state.repositories })],
  ["GET", /^\/v1\/projects\/[^/]+\/agents$/, () => ({ agents: state.agents })],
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
  ["GET", /^\/v1\/logs(\/.*)?$/, () => ({ entries: state.log.slice(0, 100), next_before: null })],
  ["GET", /^\/v1\/[a-z]+\/[^/]+\/secrets$/, () => ({ secrets: [] })],
  ["GET", /^\/v1\/groups$/, () => ({ groups: [] })],
  ["GET", /^\/v1\/users$/, () => ({ users: [] })],
  ["GET", /^\/identity\/v1\/.*/, () => ({ users: [], accounts: [], tokens: [] })],
  [
    "GET",
    /^\/analytics\/.*/,
    () => failure(503, "ANALYTICS_DISABLED", "analytics is not part of the demo"),
  ],
  [
    "POST",
    /^\/analytics\/.*/,
    () => failure(503, "ANALYTICS_DISABLED", "analytics is not part of the demo"),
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
      const groups = Array.from(match, (part) => part ?? "") as [string, string, string];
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
