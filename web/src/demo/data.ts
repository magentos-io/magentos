/** The demo's starting data: one organization, one project, and work in every state. */
import type { AgentResponse } from "@/gen/AgentResponse";
import type { ChangeDiffResponse } from "@/gen/ChangeDiffResponse";
import type { ChangeIntegrationResponse } from "@/gen/ChangeIntegrationResponse";
import type { ChangeLogEntry } from "@/gen/ChangeLogEntry";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { DeadLetterResponse } from "@/gen/DeadLetterResponse";
import type { GuardrailSetResponse } from "@/gen/GuardrailSetResponse";
import type { LeaseResponse } from "@/gen/LeaseResponse";
import type { MeResponse } from "@/gen/MeResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import type { PlacementPolicyResponse } from "@/gen/PlacementPolicyResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import type { SkillAssignment } from "@/gen/SkillAssignment";
import type { SkillResponse } from "@/gen/SkillResponse";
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
  /** Other projects of the organisation, so the console has an address to switch between. */
  otherProjects: ProjectResponse[];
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
  skills: SkillResponse[];
  skillAssignments: Record<string, SkillAssignment[]>;
  guardrails: Record<string, GuardrailSetResponse>;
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

/** The SHA-256 look-alike the demo shows for a skill's text: stable, not secret. */
export function contentHash(text: string): string {
  let h = 0x811c9dc5;
  let out = "";
  for (let round = 0; round < 8; round += 1) {
    for (let i = 0; i < text.length; i += 1) {
      h = Math.imul(h ^ text.charCodeAt(i), 0x01000193) >>> 0;
    }
    h = Math.imul(h ^ round, 0x01000193) >>> 0;
    out += h.toString(16).padStart(8, "0");
  }
  return out;
}

export function skillBody(name: string, description: string, steps: string[]): string {
  return `---\nname: ${name}\ndescription: ${description}\n---\n\n# ${name}\n\n${steps
    .map((step, index) => `${index + 1}. ${step}`)
    .join("\n")}\n`;
}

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
      agent_environment: null,
      created_at: ago(60 * 24 * 27),
    };
  });

  const marketing: ProjectResponse = {
    id: uuid(),
    mrn: "",
    name: "marketing-site",
    owner: { owner_type: "organization", owner_id: organization.id },
    max_lease_seconds: 3600,
    created_at: ago(60 * 24 * 20),
  };
  marketing.mrn = mrn("project", marketing.id);
  {
    const id = uuid();
    repositories.push({
      id,
      mrn: mrn("repository", id),
      project_id: marketing.id,
      name: "marketing-site",
      git_remote_url: "https://github.com/acme-commerce/marketing-site.git",
      default_ref: "main",
      connection_id: null,
      required_approvals: 1,
      merge_method: "squash",
      agent_environment: null,
      created_at: ago(60 * 24 * 19),
    });
  }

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
      duty: "developer",
      created_at: ago(60 * 24 * 20),
      disabled_at: null,
      host_id: null,
      owner_id: null,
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
    ["Compress the hero images", "Serve AVIF with a WebP fallback.", 20, "ready", 0, 3],
    ["Fix the broken newsletter link", "The footer link answers 404.", 40, "failed", 2, 3],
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

  const skillSpecs: [string, string, string[], boolean, number][] = [
    [
      "rust-conventions",
      "How Rust is written in this codebase: errors, naming, and tests.",
      [
        "Return structured errors at module boundaries; never `unwrap` outside tests.",
        "Name tests after the behaviour they pin, not the function they call.",
        "Run `cargo clippy --all-targets` before proposing.",
      ],
      true,
      3,
    ],
    [
      "write-a-migration",
      "Add a PostgreSQL migration with its change-log trigger.",
      [
        "Create the file in `migrations/` with the next number.",
        "Add a `record_change` trigger and hide secret columns.",
        "Add a storage test that the migration applies to a fresh database.",
      ],
      true,
      2,
    ],
    [
      "review-checklist",
      "What to check on a change before approving it.",
      [
        "Read the diff for a rule that lives in a handler instead of the domain.",
        "Confirm every new mutation takes an idempotency key.",
        "Check that the tests fail without the change.",
      ],
      true,
      1,
    ],
    [
      "release-notes",
      "Draft release notes from merged changes.",
      [
        "List merged changes since the last tag.",
        "Group them by Conventional Commit type.",
        "Ignore `chore` changes.",
      ],
      false,
      1,
    ],
    [
      "write-a-test-first",
      "Red, green, refactor: start from a failing test.",
      [
        "Write the smallest test that fails for the right reason.",
        "Make it pass with the simplest change.",
        "Refactor with the tests green; commit each step.",
      ],
      true,
      2,
    ],
    [
      "api-error-handling",
      "How the storefront API reports failures to its callers.",
      [
        "Use the error envelope with a stable `code`; never leak internals.",
        "Mark an error retryable only when repeating the call can succeed.",
        "Add a test for each new error code.",
      ],
      true,
      1,
    ],
    [
      "accessibility-review",
      "Check a UI change for keyboard and screen-reader use.",
      [
        "Tab through every new control; focus must stay visible.",
        "Give each input a label and each icon button a name.",
        "Check contrast of any new colour pair.",
      ],
      true,
      4,
    ],
    [
      "incident-triage",
      "First steps when a failing deploy is reported.",
      [
        "Find the first failing check and read its log, not the last.",
        "Revert the change if the fix is not obvious within the hour.",
        "Write what happened in the task before closing it.",
      ],
      false,
      1,
    ],
    [
      "dependency-upgrade",
      "Upgrade one dependency at a time, safely.",
      [
        "Read the changelog for breaking changes first.",
        "Upgrade one crate or package per change.",
        "Run the full test suite and note anything skipped.",
      ],
      false,
      2,
    ],
  ];
  const skills: SkillResponse[] = skillSpecs.map(
    ([name, description, steps, approved, version], index) => {
      const body = skillBody(name, description, steps);
      return {
        id: uuid(),
        organization_id: organization.id,
        name,
        description,
        body,
        version,
        content_hash: contentHash(body),
        status: approved ? "approved" : "draft",
        source:
          index === 0
            ? {
                repository: "acme-commerce/agent-skills",
                path: "rust-conventions",
                commit_sha: sha(0x51ca),
                url: "https://github.com/acme-commerce/agent-skills/tree/main/rust-conventions",
              }
            : null,
        approved_by: null,
        created_at: ago(60 * 24 * (20 - index)),
        updated_at: ago(60 * 24 * (6 - index)),
      };
    },
  );
  const skillAssignments: Record<string, SkillAssignment[]> = {};
  const first = at(skills, 0);
  skillAssignments[first.id] = [{ scope: "project", scope_id: project.id }];
  skillAssignments[at(skills, 1).id] = [{ scope: "repository", scope_id: at(repositories, 0).id }];
  skillAssignments[at(skills, 2).id] = agents
    .slice(0, 2)
    .map((agent) => ({ scope: "agent" as const, scope_id: agent.id }));

  const assign = (index: number, items: SkillAssignment[]) => {
    skillAssignments[at(skills, index).id] = items;
  };
  assign(3, []);
  assign(4, [{ scope: "project", scope_id: project.id }]);
  assign(5, [{ scope: "repository", scope_id: at(repositories, 0).id }]);
  assign(6, [{ scope: "repository", scope_id: at(repositories, 1).id }]);
  assign(
    7,
    agents.slice(2, 3).map((agent) => ({ scope: "agent" as const, scope_id: agent.id })),
  );

  const guardrailSet = (
    scope: "organization" | "project" | "repository",
    scopeId: string,
    version: number,
    guardrails: GuardrailSetResponse["document"]["guardrails"],
  ): GuardrailSetResponse => ({
    scope,
    scope_id: scopeId,
    version,
    document: { guardrails },
    defined_by: null,
    defined_at: ago(60 * 24 * 3),
  });
  const guardrails: Record<string, GuardrailSetResponse> = {
    [`organization:${organization.id}`]: guardrailSet("organization", organization.id, 2, [
      {
        name: "protect-main",
        description: "Nobody pushes to the default branch directly.",
        moments: ["propose", "integrate"],
        when: { type: "ref_matches", pattern: "refs/heads/main" },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "require_approval", approvals: 1 },
      },
      {
        name: "no-secrets-files",
        description: "Nobody changes env or key files through a proposal.",
        moments: ["propose"],
        when: {
          type: "any",
          of: [
            { type: "path_matches", pattern: "**/.env*" },
            { type: "path_matches", pattern: "**/*.pem" },
          ],
        },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "deny" },
      },
      {
        name: "tag-releases-need-two",
        description: "Release tags need two approvals.",
        moments: ["integrate"],
        when: { type: "ref_matches", pattern: "refs/tags/*" },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "require_approval", approvals: 2 },
      },
    ]),
    [`project:${project.id}`]: guardrailSet("project", project.id, 3, [
      {
        name: "agents-need-green-ci",
        description: "An agent's change integrates only once the tests passed.",
        moments: ["integrate"],
        when: { type: "actor_kind", is: "agent" },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "require_check", name: "ci/tests" },
      },
      {
        name: "no-infra-by-agents",
        description: "Agents never touch infrastructure files.",
        moments: ["propose"],
        when: {
          type: "all",
          of: [
            { type: "actor_kind", is: "agent" },
            { type: "path_matches", pattern: "infra/**" },
          ],
        },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "deny" },
      },
      {
        name: "large-change-warning",
        description: "Flag changes over 400 lines for a closer look.",
        moments: ["propose"],
        when: { type: "change_size_over", lines: 400 },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "warn" },
      },
      {
        name: "lockfile-needs-review",
        description: "A changed lockfile needs a human approval.",
        moments: ["propose", "integrate"],
        when: {
          type: "any",
          of: [
            { type: "path_matches", pattern: "Cargo.lock" },
            { type: "path_matches", pattern: "**/package-lock.json" },
          ],
        },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "require_approval", approvals: 1 },
      },
      {
        name: "claim-needs-lint",
        description: "An agent may integrate only after the lint check passed.",
        moments: ["integrate"],
        when: {
          type: "all",
          of: [
            { type: "actor_kind", is: "agent" },
            { type: "not", of: { type: "check_status", name: "ci/lint", is: "passed" } },
          ],
        },
        // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
        then: { type: "deny" },
      },
    ]),
    [`repository:${at(repositories, 2).id}`]: guardrailSet(
      "repository",
      at(repositories, 2).id,
      1,
      [
        {
          name: "infrastructure-two-eyes",
          description: "Every change to infrastructure needs two approvals.",
          moments: ["integrate"],
          when: { type: "ref_matches", pattern: "refs/heads/main" },
          // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
          then: { type: "require_approval", approvals: 2 },
        },
        {
          name: "terraform-plan-check",
          description: "The plan check must pass before a change integrates.",
          moments: ["integrate"],
          when: { type: "path_matches", pattern: "**/*.tf" },
          // biome-ignore lint/suspicious/noThenProperty: `then` is the API's name for a guardrail's effect.
          then: { type: "require_check", name: "ci/terraform-plan" },
        },
      ],
    ),
  };

  return {
    otherProjects: [marketing],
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
        "io.magentos.kit.manage",
        "io.magentos.kit.image.build",
        "io.magentos.access.manage",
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
    skills,
    skillAssignments,
    guardrails,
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
