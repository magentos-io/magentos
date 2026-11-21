# Open-Weight Model Support — Plan

| Field | Value |
|---|---|
| Written | 2026-11-10, revised the same day against `main` at `ae6224b` (1.8.0 + `magentos-client` + the operator console: `magentos-tui`, `magentos-ops`, `GET /v1/me`) |
| Status | Proposed — needs the decisions in section 3 before O1 starts |
| Audience | Magentos contributors |
| Follows | `AGENTS.md` (binding rules), `docs/MCP.md`, `docs/API.md`; the pilot plan's frozen exit criteria (2026-11-08) |
| Estimate | About 3 weeks for O1–O6, one engineer; O7 ships with the Web UI; O8 is post-pilot |

## 1. Goal

Any coding agent can do the whole Magentos lifecycle, with the same guarantees as Claude
Code, Codex CLI, or Cursor, whatever model it runs: claim, renew, propose, and recover.
That includes open-weight models served by vLLM, SGLang, Ollama, llama.cpp, or LM Studio.
We must also be able to **measure** whether a given model or harness pulls its weight.

**Principle: Magentos stays model-agnostic.** The control plane never calls a model. The
model belongs to the agent's harness. Magentos sees only an authenticated agent that calls
MCP tools or REST, and it judges the result by observed evidence, never by what the agent
claims. Supporting open models therefore means three things:

1. a harness that speaks MCP can drive any model;
2. the tool surface is robust enough for weaker tool-callers;
3. every outcome can be attributed to the model and harness that produced it.

**Non-goals:** hosting or routing inference inside Magentos, prompt management, judging
code quality (required checks do that), fine-tuning, and a first-party agent harness.

## 2. Facts from the code that shape this plan

1. **No model calls exist.** No crate depends on an LLM SDK. Provider names appear only in
   docs about MCP client setup (`docs/MCP.md`).
2. **An agent is only a name.** `agents` has `id`, `project_id`, `name`, `created_at`,
   and `disabled_at` (`migrations/0014_agent_auth.sql`); `CreateAgentRequest` carries only
   `name` (`crates/core/magentos-contracts/src/agents.rs`). Nothing records the harness or the
   model, so neither can be reported on today.
3. **The lease cap is a constant: 300 s** (`MAX_LEASE_DURATION_SECONDS`,
   `crates/server/magentos-storage/src/lib.rs:61`, applied in claim and in renew), and the MCP
   default is the same value. A local
   model that spends several minutes on one generation can miss a renewal: harnesses call
   tools only between model turns.
4. **`leases` keeps only the current lease** (one row per resource,
   `migrations/0001_foundation.sql`). History lives in `change_log` and in the
   `io.magentos.task.claimed.v1` / `lease_renewed.v1` events. Any per-lease attribution has
   to be written at claim time.
5. **MCP is stdio only, with 8 tools** whose schemas come from `magentos-contracts`. They
   refuse unknown fields and return structured errors with `retryable` and
   `idempotency_key` (`docs/MCP.md`). This design helps weak models already. What is left
   is to make errors and descriptions explicit enough for a small model to self-correct.
6. **Evidence is observed, not reported** (milestone C3). An agent that hallucinates
   success cannot get a change merged. This is the main safety net for weaker models, and
   it needs no change.
7. **The pilot's exit criteria are frozen** and name three agents (Claude Code, Codex CLI,
   Cursor). If an open-model agent joins the counted run, the comparison changes.
8. **Every front end goes through `magentos-client`.** The CLI, the MCP adapter, and the
   operator console share it, and `magentos-ops` holds the operations the CLI and the console
   both run. A new API route therefore needs a typed client method first; the CLI and the
   console add their screens on top. The `agents` CLI commands are not in the `magentos-ops`
   catalog yet (it holds release, delete, and tags).
9. **`GET /v1/me` lists capabilities** (`crates/server/magentos-api/src/routes/v1/me.rs`, 11 today,
   mirrored in `docs/API.md`). Agent management sits under `io.magentos.agent.manage`, so
   `PATCH /v1/agents/{agent_id}` needs no new capability. A new operator route that a
   console should offer does need one, and a test that the table and the route policy agree.
10. **Operator release exists.** The operator can release any lease with its epoch, and
    `io.magentos.task.released.v1` carries `"released_by": "operator"`. That is the signal
    for a human intervention, so O6 reads it instead of inventing a counter.
11. **Reads are richer.** `GET /v1/tasks` returns each task with its current lease, and
    `GET /v1/changes` filters by `repository_id`, `status`, and `limit` without a task.
    The console already shows a lease countdown and a *Needs you* queue built from them, so
    attribution added to the lease and change views reaches it almost for free.
12. **Requests are traceable.** `magentos-client` sends the idempotency key as
    `X-Request-Id`, and `magentos logs list --request-id <key>` shows what a request changed.
    `agent-e2e` (O5) uses this to attribute each step.

## 3. Decisions to take first

| # | Decision | Recommendation | Why |
|---|---|---|---|
| 1 | Does an open-model agent join the pilot? | Run it as a **separate, uncounted track** on the same repository and task pool; report it apart. Or wait until after the pilot | Keeps the frozen comparison valid while still producing data |
| 2 | How is the model recorded? | Two optional free-text fields on the agent, `harness` and `model` (1–100 chars, no control characters), set by the operator only, and **snapshotted** on each lease and change | Free text survives new models without migrations; the snapshot keeps history correct when an agent is upgraded |
| 3 | Lease cap | A per-project `max_lease_seconds`, default 300, range 60–1800 | Lets slow local models hold a task across long generations without weakening the default |
| 4 | Streamable HTTP for MCP | Build it in this plan (O4) | Many open harnesses and remote sandboxes cannot spawn a local stdio process |
| 5 | Reference stack for tests | Ollama for local development (optional Compose profile); vLLM documented for clusters | Ollama runs on a laptop; vLLM is the realistic production server |

The `model` field is a **declaration**, not a proof: Magentos cannot verify which model an
agent really ran. It is good enough for reporting, and it is never used for authorization.

## 4. Milestones

### O1 — Agent profile and attribution (≈2 days)

**Schema** (`migrations/00NN_agent_profiles.sql`; the last one today is
`0017_change_log_commits.sql`, so take the next free number after any C2 migration):

- `agents.harness TEXT NULL`, `agents.model TEXT NULL`, with the same length and blank
  checks as `name`. The existing `record_change` trigger on `agents` already covers the
  new columns.
- `leases.holder_harness`, `leases.holder_model` (nullable), written by `claim` in the same
  transaction as the epoch.
- `changes.agent_harness`, `changes.agent_model` (nullable), copied from the lease at
  `propose`. They are immutable like `base_sha` and `result_sha`.

**Contracts:** `CreateAgentRequest` gains optional `harness` and `model`, plus a new
`UpdateAgentRequest`; `AgentResponse`, `LeaseResponse` (the lease on `GET /v1/tasks` and
`GET /v1/tasks/{task_id}`), and `ChangeResponse` expose the values. Validation goes in
contracts and is unit-tested.

**API:** `PATCH /v1/agents/{agent_id}`, operator only (`io.magentos.agent.manage`),
idempotency scope `agents.update`. The `io.magentos.task.claimed.v1` and
`io.magentos.change.proposed.v1` payloads gain `harness` and `model`. They are optional
fields, so the event version stays `v1`.

**Client and CLI:** an `update_agent` method in `magentos-client` and a profile on
`create_agent`; then `magentos agents create --harness <h> --model <m>` and
`magentos agents update`. The operation joins the `magentos-ops` catalog (`Danger::Safe`,
capability `io.magentos.agent.manage`) only when the console gets an agents screen (O7).

**MCP:** no new tool. An agent cannot change its own profile.

**Tests**

- validation of both fields;
- the snapshot happens at claim;
- an update after a claim does not rewrite the lease or the change;
- an idempotent replay of create and update;
- `change_log` attributes the update to the operator;
- an operator release keeps the snapshot on the lease row, and the next claim overwrites it
  with the new holder's profile;
- an agent token gets `403` on `PATCH /v1/agents/{agent_id}`.

**Docs:** `docs/API.md` (agents and the event payloads), `docs/MCP.md` (setup example with
`--model`).

### O2 — Per-project lease cap and renewal hints (≈1.5 days)

- `projects.max_lease_seconds INTEGER NOT NULL DEFAULT 300 CHECK (between 60 and 1800)`.
  Storage reads it instead of the constant, inside the claim and renew transactions.
- The claim and renew responses add `max_lease_seconds` and `renew_before`, set to
  `expires_at` minus one third of the granted duration. That gives a weak model a concrete
  instruction, not arithmetic to do. `LeaseResponse` is shared with the task list, so the
  console and the CLI show the same fields.
- Claim and renew both read the cap, so the constant goes away in both places. The operator
  release is unaffected: it expires the lease at once.
- The MCP default for `requested_lease_seconds` becomes "the project cap" instead of a
  hard-coded 300.
- **Tests:** the cap is applied at the project's value, values above the cap are clamped,
  renew stays fenced by epoch, and the default stays 300.
- **Docs:** `docs/API.md` (lease section; its "Duration" line still says the cap is 300
  seconds), `docs/MCP.md` (renewal guidance).

### O3 — MCP hardening for weaker tool-callers (≈3 days)

1. **Budget the tool list.** Keep `tools/list` under about 2,500 tokens. Each tool gets a
   one-line purpose and a one-line "call this when…", and no prose beyond that. A
   unit test asserts the size, so the list cannot grow silently.
2. **Self-correcting validation errors.** `VALIDATION_FAILED` gains `field`, `expected`
   (such as `"integer, the lease_epoch returned by task_claim"`), and `received`. The schema
   stays strict: wrong types are refused, not coerced.
3. **Next-step hints.** Successful results carry a short structured `next`, such as
   `{"tool": "task_renew", "before": "…", "lease_epoch": 2}` after a claim. A small model can
   follow it without re-reading the instructions.
4. **MCP prompt `magentos_workflow`.** The working loop, served as a prompt for harnesses
   that support prompts. The server instructions keep the same text for those that don't.
5. **Conformance transcripts.** Scripted MCP sessions (`crates/front-ends/magentos-mcp/tests`) replay
   the typical mistakes we expect from weaker models:
   - an epoch passed as a string;
   - a missing `lease_epoch`;
   - a propose before a claim;
   - a retry with a new key after an uncertain propose;
   - a renew after expiry.

   Each must end in a structured error the model can act on.

**Docs:** `docs/MCP.md` (errors, hints, prompt).

### O4 — Streamable HTTP transport (≈3 days)

- `magentos-mcp --transport http --listen <addr>` serves the same tools. The bearer token
  is the agent token, in the `Authorization` header. There is still one identity per
  connection and no token in tool arguments.
- TLS terminates at the ingress. The local Compose file exposes it only on `127.0.0.1`.
- **Tests:** the existing stdio tests also run over HTTP, against the same in-process API
  and two concurrent sessions with different agents.
- **Docs:** `docs/MCP.md` (HTTP setup), `docs/LOCAL_DEVELOPMENT.md` (port).

### O5 — Reference setups and a compatibility matrix (≈3 days)

- **`docs/OPEN_MODELS.md`**: tested MCP client configurations for harnesses that support
  MCP and an OpenAI-compatible endpoint. Candidates:
  - Codex CLI with a local or custom provider;
  - OpenCode;
  - Goose;
  - Cline;
  - Qwen Code.

  Verify each against its current version before listing it. Each entry also covers how
  to point the harness at Ollama or vLLM.
- **Compose profile `models`** (opt-in, never started by default): an Ollama service for
  local runs. GPU support is documented but optional.
- **`scripts/agent-e2e`**: seeds a task on `magentos-io/test-connection`, starts a harness
  against a given model, and records the outcome from the change log, with no human in the
  loop. It reads the result from `GET /v1/changes?status=` and `magentos logs list
  --request-id`, and counts any `released_by: operator` event as a failed run. It is run by hand or nightly, never in the default `cargo test`.
- **Compatibility matrix**, published in `docs/OPEN_MODELS.md`: harness × model ×
  {MCP-only lifecycle completed, validation errors per task, missed renewals, stale
  changes}. A combination is **supported** when it completes the lifecycle on 3 of 3
  seeded tasks, with no missed renewal at the default cap.

### O6 — Reporting by model and harness (≈2 days, after milestone D1)

- `GET /v1/reports/pilot` accepts `group_by=agent|harness|model`. Grouping uses the
  **snapshots** from O1, never the agent's current profile.
- Metrics per group:
  - accepted changes;
  - human interventions per accepted change;
  - median claim → merged time;
  - stale and rejected rates;
  - expired-lease rate;
  - post-merge regressions.

  They use the same definitions as the pilot plan. A human intervention is a
  `released_by: operator` release, plus the other operator actions the pilot plan counts.
- A new capability `io.magentos.report.read` (operator only) in `contracts::capability`,
  `me.rs`, and the `docs/API.md` table, so a console shows the report only when allowed.
- Client and CLI: a `report` method in `magentos-client`, then `magentos report --by model`.
  Pure domain code computes the medians, with unit tests on a seeded history.
- **Caveat stated in the report:** harness and model are confounded unless the same harness
  runs several models. The matrix in O5 is designed to separate them.

### O7 — Console and Web UI surfaces (console part after O1, Web UI part with the Web UI milestone)

- **Operator console (`magentos-tui`), after O1.** The Task screen and the lease column of
  the task list show the `harness`/`model` snapshot beside the holder, and the change list
  shows the snapshot that produced each change. Rendering tests use `TestBackend`, as the
  existing screens do, and `docs/TUI.md` is updated. A later agents screen runs the profile
  update through the `magentos-ops` catalog.
- The Web UI agents list and agent detail show `harness` and `model`, the renewal health
  (missed renewals, expired leases), and the token state.
- Web UI task and change views show the model snapshot that produced the change.
- The report page shows the O6 metrics as small multiples per model, with a table view.
- Both front ends reuse `core` and `magentos-ops`; neither adds logic that belongs in the
  API, the domain crate, or storage.
- The UI never calls a model. Any later AI feature, such as a diff summary, goes through
  a server-side, provider-agnostic gateway with an OpenAI-compatible API, never from the
  browser.

### O8 — Runners and in-cluster inference (target architecture, after the pilot)

- Runner classes per model: the assignment carries the inference endpoint and model name
  as configuration, never as a credential with repository scope.
- Network policy: a runner's egress reaches only the internal inference service and the Git
  host. Code and prompts never leave the cluster, which is the main reason to self-host.
- Scheduling: a task may require a runner class (for example, `model_class=large`).
  Capacity and queue-time metrics are tracked per class.
- GPU node pools and autoscaling are covered by the deployment plan, not by Magentos code.

## 5. Test plan

| Test | Required outcome | Milestone |
|---|---|---|
| Agent profile validation | Blank, oversized, or control-character values are refused | O1 |
| Profile updated after a claim | Lease and change keep the snapshot taken at claim | O1 |
| Replay of create/update with the same key | Same response, no second `change_log` entry | O1 |
| Task list after a claim | The lease carries the claimant's snapshot | O1 |
| Claim above the project cap | Granted duration equals the cap | O2 |
| `tools/list` size | Under the token budget | O3 |
| Scripted mistake transcripts | Each ends in a structured error naming the field and the fix | O3 |
| Stdio suite over HTTP | Same outcomes; two agents cannot see each other's identity | O4 |
| `agent-e2e` with a local model | Lifecycle recorded end to end with no human action | O5 |
| Report grouped by model on seeded history | Exact counts and medians; regrouping writes no `change_log` rows | O6 |
| `GET /v1/me` after O6 | Operator lists `io.magentos.report.read`; an agent does not | O6 |
| Console render with a snapshot | Task screen and lease column show `harness`/`model` | O7 |

Every milestone passes the full gate in `AGENTS.md`, which now includes
`cargo clippy --package magentos-cli --features tui --all-targets -- -D warnings`: the
contract changes in O1, O2, and O6 touch types the console compiles against.

## 6. Security

- Agents remain untrusted, whatever their model: same project-scoped tokens, no
  repository-wide or protected-ref credentials, evidence observed from the Git host.
- `harness` and `model` are labels for reporting only. No authorization decision reads
  them.
- Self-hosted inference keeps source code inside the organization. Magentos itself never
  receives prompts or model output, only commits, through the Git host.
- Agent logs, once runners exist, can contain source code: they follow the artifact
  retention policy in S3.

## 7. Risks

| Risk | Mitigation |
|---|---|
| Weak tool calling: wrong arguments, forgotten epoch | O3 errors and hints; O5 matrix excludes combinations that fail |
| Long local generations miss renewals | O2 per-project cap and `renew_before`; the matrix measures missed renewals |
| Harness MCP support changes between releases | The matrix records harness versions; `agent-e2e` re-run on upgrade |
| Results confounded between harness and model | Same harness across several models in O5; caveat in the report |
| Pilot validity if the track is mixed in | Decision 1: separate, uncounted track |

## 8. Schedule

| Milestone | Estimate | Depends on |
|---|---|---|
| O1 Agent profile and attribution | 2 days | Decisions 1–2; C2's migration landed |
| O2 Lease cap and hints | 1.5 days | Decision 3 |
| O3 MCP hardening | 3 days | O2 (hints reuse `renew_before`) |
| O4 Streamable HTTP | 3 days | — |
| O5 Reference setups and matrix | 3 days | O1, O3; O4 for remote harnesses |
| O6 Reporting by model | 2 days | O1, milestone D1 |
| O7 Console and Web UI surfaces | console after O1; Web UI with the Web UI | O1, O6 |
| O8 Runners and in-cluster inference | post-pilot | Runner protocol |

O1–O3 can start alongside milestone C without blocking it. O6 waits for the pilot report.
