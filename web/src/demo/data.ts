/** The demo's starting data: one organization, one project, and work in every state. */
import type { AgentResponse } from "@/gen/AgentResponse";
import type { ChangeDiffResponse } from "@/gen/ChangeDiffResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { DeadLetterResponse } from "@/gen/DeadLetterResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import type { MeResponse } from "@/gen/MeResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import type { PlacementPolicyResponse } from "@/gen/PlacementPolicyResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import type { TagResponse } from "@/gen/TagResponse";
import type { TaskResponse } from "@/gen/TaskResponse";

/** The item at \`index\`; the seeds below know it exists. */
function at<T>(list: T[], index: number): T {
  const item = list[index];
  if (item === undefined) throw new Error(`no seed at ${index}`);
  return item;
}

let counter = 0;
/** A UUID that is unique within the page and readable in the console. */
export function uuid(): string {
  counter += 1;
  return `5e1f0000-0000-4000-8000-${counter.toString(16).padStart(12, "0")}`;
}

export type DemoTask = TaskResponse & { blocked?: boolean };

export type DemoState = {
  me: MeResponse;
  organization: OrganizationResponse;
  project: ProjectResponse;
  repositories: RepositoryResponse[];
  agents: AgentResponse[];
  tasks: DemoTask[];
  leases: Record<string, LeaseResponse>;
  changes: ChangeResponse[];
  integrations: Record<string, ChangeIntegrationResponse>;
  diffs: Record<string, ChangeDiffResponse>;
  tags: Record<string, TagResponse[]>;
  messages: { task_id: string; body: string; at: string }[];
  deadLetters: DeadLetterResponse[];
  log: ChangeLogEntry[];
  placement: PlacementPolicyResponse;
};

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const later = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();
const sha = (seed: number) => seed.toString(16).padStart(8, "0").repeat(5).slice(0, 40);
const mrn = (kind: string, id: string) => `mrn:io.magentos:${kind}:${id}`;

const PATCH = `@@ -41,9 +41,18 @@ impl Cart {
     pub fn total(&self) -> Money {
-        self.lines.iter().map(|l| l.price).sum()
+        self.lines
+            .iter()
+            .map(|line| line.price * line.quantity)
+            .sum::<Money>()
+            .apply(&self.discount)
     }
+
+    /// Lines whose stock ran out since they were added.
+    pub fn unavailable(&self, stock: &Stock) -> Vec<&Line> {
+        self.lines.iter().filter(|l| !stock.has(l.sku, l.quantity)).collect()
+    }
 }`;

export function seed(): DemoState {
  const organization: OrganizationResponse = {
    id: uuid(),
    mrn: "",
    name: "Acme Commerce",
    created_at: ago(60 * 24 * 30),
  };
  organization.mrn = mrn("organization", organization.id);
  const project: ProjectResponse = {
    id: uuid(),
    mrn: "",
    name: "storefront",
    owner: { owner_type: "organization", owner_id: organization.id },
    max_lease_seconds: 3600,
    created_at: ago(60 * 24 * 28),
  };
  project.mrn = mrn("project", project.id);

  const repositories: RepositoryResponse[] = [
    "storefront-api",
    "storefront-web",
    "infrastructure",
  ].map((name) => {
    const id = uuid();
    return {
      id,
      mrn: mrn("repository", id),
      project_id: project.id,
      name,
      git_remote_url: `https://github.com/acme-commerce/${name}.git`,
      default_ref: "main",
      connection_id: null,
      required_approvals: 1,
      merge_method: "squash",
      created_at: ago(60 * 24 * 27),
    };
  });

  const agentSpecs: [string, string, string][] = [
    ["claude-ada", "claude-code", "claude-opus"],
    ["codex-bea", "codex", "gpt-5-codex"],
    ["cursor-cy", "cursor", "claude-sonnet"],
  ];
  const agents: AgentResponse[] = agentSpecs.map(([name, harness, model]) => {
    const id = uuid();
    return {
      id,
      mrn: mrn("agent", id),
      project_id: project.id,
      name,
      harness,
      model,
      created_at: ago(60 * 24 * 20),
      disabled_at: null,
      host_id: null,
    };
  });

  const taskSpecs: [string, string, number, string, number, number][] = [
    [
      "Apply discounts to the cart total",
      "Totals ignore coupon codes and line quantities.",
      40,
      "ready",
      0,
      0,
    ],
    [
      "Retry failed payment webhooks with backoff",
      "Webhook delivery gives up after one failure.",
      60,
      "ready",
      0,
      1,
    ],
    [
      "Add stock check before checkout",
      "Reject carts with lines whose stock ran out.",
      30,
      "running",
      1,
      0,
    ],
    [
      "Migrate product search to the new index",
      "Move queries from the legacy search cluster.",
      20,
      "claimed",
      1,
      1,
    ],
    [
      "Fix Safari layout shift on product page",
      "The gallery jumps when images load.",
      10,
      "change_proposed",
      1,
      2,
    ],
    [
      "Paginate the orders endpoint",
      "GET /orders returns every order.",
      50,
      "change_proposed",
      2,
      0,
    ],
    [
      "Upgrade Terraform provider to 5.x",
      "Pin and plan the AWS provider upgrade.",
      5,
      "completed",
      1,
      2,
    ],
    [
      "Document the webhook signature scheme",
      "Describe HMAC headers and replay window.",
      0,
      "completed",
      1,
      0,
    ],
    ["Remove unused feature flags", "Delete flags older than two releases.", -10, "failed", 3, 1],
    ["Add rate limiting to login", "Limit attempts per IP and per account.", 70, "blocked", 0, 0],
  ];
  const tasks: DemoTask[] = taskSpecs.map(
    ([title, description, priority, status, attempts, repo], index) => {
      const id = uuid();
      return {
        id,
        mrn: mrn("task", id),
        repository_id: at(repositories, repo).id,
        title,
        description,
        priority,
        base_sha: sha(index + 1),
        status,
        version: 1,
        created_at: ago(240 - index * 17),
        attempts,
        max_attempts: 3,
        kind: "work",
        blocked: status === "blocked",
      };
    },
  );

  const leases: Record<string, LeaseResponse> = {};
  const holder = (task: DemoTask, agent: AgentResponse, epoch: number) => {
    leases[task.id] = {
      holder_id: agent.id,
      epoch,
      expires_at: later(9),
      holder_harness: agent.harness,
      holder_model: agent.model,
      renewed_at: ago(1),
    };
  };
  holder(at(tasks, 2), at(agents, 0), 1);
  holder(at(tasks, 3), at(agents, 1), 1);

  const changes: ChangeResponse[] = [];
  const integrations: Record<string, ChangeIntegrationResponse> = {};
  const diffs: Record<string, ChangeDiffResponse> = {};
  const propose = (task: DemoTask, agent: AgentResponse, status: string, checks: string) => {
    const id = uuid();
    const change: ChangeResponse = {
      id,
      mrn: mrn("change", id),
      task_id: task.id,
      proposed_by: agent.id,
      lease_epoch: 1,
      agent_harness: agent.harness,
      agent_model: agent.model,
      base_sha: task.base_sha,
      result_sha: sha(900 + changes.length),
      branch: `magentos/${id.slice(-6)}`,
      status,
      version: 1,
      created_at: ago(30),
    };
    changes.push(change);
    integrations[id] = {
      change_id: id,
      status,
      pull_request: null,
      checks: ["cargo test", "clippy", "fmt"].map((name) => ({
        name,
        commit_sha: change.result_sha,
        app_slug: "ci",
        status: "completed",
        conclusion: checks,
        completed_at: ago(25),
        observed_at: ago(25),
      })),
      reviews: [],
      required_approvals: 1,
      merge_method: "squash",
      merge_sha: null,
      outcome: null,
    };
    diffs[id] = {
      base_sha: change.base_sha,
      result_sha: change.result_sha,
      commits: [{ sha: change.result_sha, summary: task.title, author: agent.name }],
      files: [
        { path: "src/cart.rs", status: "modified", additions: 9, deletions: 1, patch: PATCH },
        { path: "tests/cart.rs", status: "added", additions: 24, deletions: 0, patch: null },
      ],
      truncated: false,
    };
  };
  propose(at(tasks, 4), at(agents, 2), "validated", "success");
  propose(at(tasks, 5), at(agents, 0), "validated", "success");
  propose(at(tasks, 6), at(agents, 1), "integrated", "success");
  propose(at(tasks, 7), at(agents, 0), "integrated", "success");
  for (const [index, merged] of [
    [2, 777],
    [3, 778],
  ] as const) {
    const integration = integrations[at(changes, index).id];
    if (integration) integration.merge_sha = sha(merged);
  }

  const tags: Record<string, TagResponse[]> = {
    [project.id]: [
      { key: "team", value: "checkout", created_at: ago(500) },
      { key: "tier", value: "production", created_at: ago(500) },
    ],
  };

  const deadLetters: DeadLetterResponse[] = [
    {
      id: uuid(),
      mrn: "",
      destination: "io.magentos.analytics",
      event_type: "io.magentos.change.proposed.v1",
      aggregate_type: "change",
      aggregate_id: at(changes, 0).id,
      attempts: 8,
      last_error: "connection refused: analytics:8084",
      dead_lettered_at: ago(45),
    },
  ];
  at(deadLetters, 0).mrn = mrn("dead-letter", at(deadLetters, 0).id);

  const log: ChangeLogEntry[] = tasks.slice(0, 6).map((task, index) => ({
    id: 900 - index,
    occurred_at: ago(index * 7 + 1),
    transaction_id: 4000 - index,
    table: "tasks",
    record_key: task.id,
    change: "update",
    resources: [task.id],
    actor_kind: index % 2 ? "agent" : "operator",
    actor: index % 2 ? at(agents, index % 3).name : "demo-operator",
    request_id: null,
    operation: index % 2 ? "task.claim" : "task.create",
    before: null,
    after: task as unknown as ChangeLogEntry["after"],
    delta: {},
  }));

  return {
    me: {
      principal: { kind: "operator" },
      server_version: "demo",
      capabilities: [
        "io.magentos.catalog.manage",
        "io.magentos.catalog.create",
        "io.magentos.agent.manage",
        "io.magentos.task.create",
        "io.magentos.task.update",
        "io.magentos.task.release",
        "io.magentos.task.release_any",
        "io.magentos.task.requeue",
        "io.magentos.task.delete",
        "io.magentos.task.message",
        "io.magentos.change.approve",
        "io.magentos.change.reject",
        "io.magentos.change.review",
        "io.magentos.tag.write",
        "io.magentos.tag.set",
        "io.magentos.delivery.manage",
        "io.magentos.delivery.retry",
        "io.magentos.agent.disable",
      ],
    },
    organization,
    project,
    repositories,
    agents,
    tasks,
    leases,
    changes,
    integrations,
    diffs,
    tags,
    messages: [],
    deadLetters,
    log,
    placement: {
      project_id: project.id,
      version: 0,
      policy: {
        strategy: "balanced",
        reservation_window_seconds: 300,
        switch_margin: 0.1,
        exploration: 0,
        rules: [],
      },
      defined_by: null,
      defined_at: null,
    },
  };
}
