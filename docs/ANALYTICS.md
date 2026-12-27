# Analytics

`magentos-analytics` turns what happens in Magentos into metrics, cut by
dimensions over time, and into estimates. Dashboards, cost tracking, alerts,
exports, and runner placement all ask it. It is a service of its own, like the
identity service: it owns its database, `magentos_analytics`, learns
everything from events, and never reads another service's database. Every
other service works without it ([ADR 0001](adr/0001-analytics-is-a-separate-service.md)).

## Principles

- **One input, the CloudEvent.** The control plane's events arrive from NATS;
  later sources (runner reports, OTLP) are turned into the same envelope at
  the edge ([ADR 0002](adr/0002-every-source-becomes-a-cloudevent.md)).
- **Raw events are kept**, and facts are projections of them, so a new or
  changed projection is rebuilt from history.
- **Trust is explicit.** A fact the control plane witnessed is `observed`; one
  a runner reports is `reported`, and decisions never rest on it
  ([ADR 0004](adr/0004-placement-trusts-only-observed-facts.md)).
- **Freshness is explicit.** Answers say how current they are (`as_of`,
  `lag_seconds`).
- **PostgreSQL, behind traits**, so a columnar store can replace it later
  ([ADR 0003](adr/0003-analytics-on-postgresql-behind-traits.md)).

## Running it

`docker compose up analytics` starts it on port 8086, with its database
created on first start. The API forwards `/analytics` to it when
`MAGENTOS_ANALYTICS_URL` names it, as compose does (docs/API.md).

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | The analytics database, created when missing |
| `MAGENTOS_IDENTITY_URL` | required | The identity service, whose tokens callers present |
| `MAGENTOS_IDENTITY_ISSUER` | `<identity URL>/identity` | The `iss` of those tokens |
| `MAGENTOS_ANALYTICS_BIND_ADDRESS` | `0.0.0.0:8086` | Where the HTTP server listens |
| `MAGENTOS_NATS_URL` | unset | The control plane's bus; unset, nothing is ingested |
| `MAGENTOS_EVENT_STREAM` | `MAGENTOS_EVENTS` | Its JetStream stream |
| `MAGENTOS_EVENT_CONSUMER` | `magentos-analytics` | Durable consumer name, shared by the replicas |
| `MAGENTOS_ANALYTICS_METRICS_DIR` | unset | TOML files that add or replace metrics |
| `MAGENTOS_ANALYTICS_ROLLUP_SECONDS` | `10` | Seconds between two refreshes of the rollups |
| `MAGENTOS_ANALYTICS_POINT_RETENTION_DAYS` | `30` | Days OpenTelemetry points, and their raw events, are kept |
| `MAGENTOS_ANALYTICS_EXPORT_URL` | unset | Where daily exports go (`s3://bucket/prefix` or `file:///path`); unset, nothing is exported |
| `MAGENTOS_ANALYTICS_EXPORT_DELAY_HOURS` | `2` | Hours after a day ends before it is exported |
| `MAGENTOS_ANALYTICS_EVALUATE_SECONDS` | `60` | Seconds between two evaluations of the alert rules and publications of estimates |

The service's PostgreSQL role creates the `magentos_analytics_reader` role on
its first start, which takes `CREATEROLE`; without it, an administrator
creates that role (`NOLOGIN`) and grants it to the service's role first.

## Ingestion

Every event takes one path, whatever its source
(`magentos_analytics::Pipeline`):

1. **Normalize** payloads recorded before their contract was typed, and lift
   old versions of a type to the current one (`contract::Upcaster`).
2. **Check** the event against its contract: the `io.magentos` namespace, and
   for typed events the payload published in [docs/events](events/README.md).
3. **Record it once** in `raw_events`, keyed by its CloudEvents `source` and
   `id`, so a redelivery, or the same event read from the bus and from the
   history, changes nothing.
4. **Project** it, in the same transaction, into the facts of every
   projection that reads its type.

An event its contract or a projection refuses is kept in `dead_events` with
the reason, and acknowledged: it would fail again. A message that is not
even a CloudEvent is kept under its subject and place in the stream, so a
redelivery keeps it once. Only a database failure
makes the bus deliver it again.

### Sources

- **The bus**, live: a durable JetStream consumer of `io.magentos.>`, from the
  start of the stream on its first run. Only services publish there, so its
  facts are `observed`.
- **The history**, once: the bus keeps 30 days of events, so a deployment that
  starts analytics later reads the rest from the control plane:

  ```bash
  MAGENTOS_API_URL=http://api:8080/ MAGENTOS_TOKEN=<operator token> \
    magentos-analytics backfill
  ```

  The token must read the history (`io.magentos.events.export`); it travels in
  the environment and the service keeps no copy. The backfill resumes where it
  stopped, and overlaps safely with the bus.

## Facts

Projections (`magentos_analytics::projections`) turn events into tables of
facts and the dimensions they are cut by. Queries read two views that
resolve every dimension:

| View | One row per | Holds |
|---|---|---|
| `attempts` | lease of a task, from its claim to its first ending | agent, harness, model, project, repository, `outcome` (`released`, `expired`, `integrated`, `not_integrated`), `duration_seconds` |
| `changes` | proposed change | when it was proposed, validated, approved, and ended; its latest `status`; `integration_seconds` |

One more view holds what [skills](SKILLS.md) were handed to which task, from
`io.magentos.skill.delivered.v1`:

| View | One row per | Holds |
|---|---|---|
| `skill_deliveries` | skill handed to a task's agent | `skill`, `version`, `scope` it was assigned at, and the `outcome` and `duration_seconds` of the attempt it was for (empty while it runs) |

It records what was given, not what was read: the harness does not say, and no
figure here claims it. The built-in metrics are `skill.deliveries`,
`skill.integrated_deliveries` and `skill.attempt_duration_p50`; cut by `skill`
and `version`, they relate what agents were given to how their attempts ended.
That is a correlation, not a cause: skills go to the tasks they were assigned
to. Nothing depends on them, and skills reach agents without analytics.

One more view holds what happened to each [flow](FLOWS.md) run, from
`io.magentos.flow.started.v1`, `step_advanced.v1`, `blocked.v1` and
`finished.v1`:

| View | One row per | Holds |
|---|---|---|
| `flow_events` | flow event | the `flow` and the `flow_scope` it came from, the `step`, the `event` (`started`, `step_advanced`, `blocked`, `finished`), the run's `status`, and `run_seconds` on a `finished` row |

The built-in metrics are `flow.started`, `flow.finished`, `flow.completed`,
`flow.blocked` and `flow.duration_p50`. `flow.completed` over `flow.finished`
is the share of runs that went all the way; `flow.blocked` cut by `step` shows
where runs wait. `agent`, `harness` and `model` are empty here: a run is not
an attempt. Nothing depends on them, and flows run without analytics.

Refused splits are counted too, from `io.magentos.task.split_refused.v1`:

| View | One row per | Holds |
|---|---|---|
| `split_refusals` | refused split | the `task`, the `agent` that asked (empty for a person), and the `kind`: `forbidden` (the duty, mode, or lease did not allow it) or `limit` (a cap was reached) |

The built-in metric is `task.split_refused`; cut by `kind` and `agent` it shows
whether limits are too tight or an agent keeps asking for what it may not do.
The reason's text is not kept, and a dry run is not a refusal (see
[SUBTASKS.md](SUBTASKS.md)).
Two more views hold what guardrails decided ([GUARDRAILS.md](GUARDRAILS.md)),
from `io.magentos.guardrail.evaluated.v1`:

| View | One row per | Holds |
|---|---|---|
| `guardrail_evaluations` | judgement of a task at a moment | `moment`, `verdict` (`allow`, `warn`, `require`, `deny`) |
| `guardrail_nodes` | node of a guardrail's tree, per judgement | `guardrail`, `node` (its path, such as `when.of[1]`), `node_kind`, `result` (`matched`, `not_matched`, `skipped`) |

They hold names and paths in trees, never a changed path or file content. The
built-in metrics are `guardrail.evaluations`, `guardrail.denials`,
`guardrail.node_matches` and `guardrail.node_evaluations`; cutting the last
two by `guardrail` and `node` shows which nodes decide, and which never held
(dead nodes) or always held. Nothing depends on them: guardrails are judged
and enforced without analytics.

One more view holds what agents found when they verified a change
([VERIFICATION.md](VERIFICATION.md)), from
`io.magentos.change.test_recorded.v1` (only a test's final report) and
`io.magentos.change.agent_reviewed.v1`:

| View | One row per | Dimensions |
|---|---|---|
| `verifications` | final test or review report | `kind` (`test`, `review`), `outcome` (`passed`, `failed`, `approved`, `rejected`), `container`, `change`, `task`, `agent`; measures `checks`, `failed_checks`, `findings` |

The built-in metrics are `verification.tests`, `verification.test_pass_rate`,
`verification.reviews`, `verification.review_approval_rate` and
`verification.findings`; cutting the last by `agent` shows which reviewers
find the most. Rows hold counts and results, never a finding's text or a
check's output.

The console's inventory shows these figures over the last 30 days, and
leaves them out, without an error, when the deployment runs no analytics:

- **Skills.** Each approved skill's card says how often it was delivered and
  the share of those attempts that were integrated; the skill's page breaks
  that down by version, with the median attempt. It is a correlation, not a
  cause, and the page says so.
- **Guardrails.** The list says how often each rule was judged and how often
  its whole condition held, and how the judgements ended by verdict. The tree
  shows, per node, how often it held, and flags a node that never held (dead?)
  or always did (needed?) once at least 20 judgements say so. The figures are
  those of the scope shown (the project's or the repository's), and they follow
  node paths, so the tree shows none while it has unsaved edits.

`task` is a dimension of `attempts`, `changes`, `phases`, `checks`, and `usage`, so a query can
filter or group by one task (the console's task Insights tab does). The hourly rollups do not
key by it, which would make a row per task and hour: a query that names `task` reads the facts.

Dimensions keep identifiers, names, and links only, never titles,
descriptions, or URLs. An agent's profile keeps its history
(`dim_agent_history`), so an attempt is cut by the harness and model in force
when it ran.

### Writing a projection

A projection implements `Projection`: the event types it `reads`, how it
`apply`s one inside the transaction that records it, and how it `reset`s
its tables. Add it to `projections::all()` and its tables in a new migration.

- **Order does not matter.** Events are redelivered and arrive out of order,
  so a projection upserts by key and keeps, per field, the value of the
  latest event time (or the first, for an ending). The tests apply a whole
  lifecycle in shuffled orders, with repeats, and expect the same facts.
- A projection that cannot work that way says `ordered() == true`: it then
  gets each aggregate's events in `sequence` order, and an early event waits
  in `raw_events` until the gap is filled.
- **Bumping `version()`** rebuilds it at the next start. Rebuild one by hand
  with `magentos-analytics rebuild <name>`. A rebuild runs in one
  transaction: queries keep reading the old facts until it commits, and new
  events wait.

### Erasure

When a resource is deleted (`io.magentos.resource.deleted.v1`), its
identifier is replaced everywhere (recorded events, facts, dimensions) by a
random one, and the names and text its own events carried are dropped.
Counts and durations stay true and its facts still group together, but
nothing leads back to it. A rebuild does not undo an erasure.

## Queries

Callers ask for metrics by name, grouped and filtered by dimensions, over a
time range; they never write SQL.

```json
POST /analytics/v1/query
{
  "metrics": ["attempt.success_rate", "attempt.duration_p50"],
  "group_by": ["repository"],
  "filters": [{"dimension": "harness", "op": "in", "values": ["claude-code", "codex"]}],
  "time": {"from": "2026-11-01T00:00:00Z", "to": "2026-12-01T00:00:00Z", "grain": "day"},
  "limit": 1000
}
```

The answer is a table: `columns` (`time` when a grain is given, then the
dimensions, then the metrics with their unit), `rows`, `truncated` when rows
past the limit were left out, and `freshness`. A metric with no facts in a
bucket is `null`.

### Budgets

Every query has a budget, so no caller can slow the service for the others:
at most 10 metrics, 3 dimensions to group by, 20 filters, 10,000 rows, and
2,000 time buckets; it runs read-only and is cancelled after 5 seconds
(`422 QUERY_TOO_EXPENSIVE`).

### Scope, twice

An agent reads its own project; the operator and administrators read every
project. The compiler adds the caller's project to every query, and
PostgreSQL's row-level security enforces it again: queries run as the
`magentos_analytics_reader` role, which reads only the query views, and the
policies of `migrations/analytics/0003_query_access.sql` hide other
projects' rows. A test runs a query compiled for the whole deployment under
one project's scope, to prove the second guard holds on its own.

## Metrics

| Metric | Unit | Measures |
|---|---|---|
| `change.throughput` | count | Changes integrated |
| `change.lead_time_p50`, `_p90` | seconds | From a task's creation to the integration of its change |
| `change.integration_time_p50` | seconds | From a change's proposal to its end |
| `task.time_to_claim_p50` | seconds | From a task's creation to its first claim |
| `attempt.started` | count | Claims |
| `attempt.ended` | count | Attempts ended; by `outcome`, how |
| `attempt.duration_p50`, `_p90` | seconds | From a claim to the end of its attempt |
| `attempt.success_rate` | ratio | Ended attempts whose change was integrated |
| `task.queue_depth_max`, `_avg` | count | Tasks waiting for a claim at the end of each hour, blocked ones included: the most, or the average, over a bucket |
| `phase.duration_p50` | seconds | A phase of an attempt (`clone`, `prepare`, `harness`, `checks`, `push`), *reported*; `push` is reported only for a session that has a commit to push |
| `check.pass_rate` | ratio | Local check runs that passed, *reported* |
| `check.duration_p50` | seconds | A local check run, *reported* |
| `usage.tokens`, `usage.input_tokens`, `usage.output_tokens` | tokens | Model tokens used, *reported* |
| `usage.cost` | usd | What those tokens cost, at the price in force when they were used (see [Cost](#cost)) |

Attempts are cut by `project`, `repository`, `agent`, `harness`, `model`,
`outcome`, and `trust`; changes by the same with `status` for `outcome`; the
queue by `project` and `repository`. Phases add `phase` and `outcome`
(`succeeded` or `failed`), checks add `check` and `outcome` (`passed` or
`failed`), and usage's `model` is the one the harness reported using.

### Defining a metric

A metric is TOML (`src/semantic/metrics.toml` holds the built-in ones); a
deployment adds or replaces some with files in
`MAGENTOS_ANALYTICS_METRICS_DIR`:

```toml
[[metrics]]
name = "attempt.expired"
description = "Attempts whose lease lapsed."
unit = "count"
source = "attempts"          # attempts, changes, queue, phases, checks, usage
time = "ended_at"            # a time column of the source
kind = "simple"              # simple, ratio, or percentile
aggregate = "count"          # count, sum, avg, min, max; all but count take a column
filters = [{ dimension = "outcome", op = "eq", values = ["expired"] }]
```

A `ratio` counts the facts that also pass its `numerator` filters, over all
of them; a `percentile` takes a `column` and a `percentile` between 0 and 1.
A `gauge` is a level sampled every hour, such as the queue: at each sample it
sums its `column` across what the query does not group by, then aggregates
the samples of a bucket by `over_time` (`avg`, `min`, or `max`).
Definitions name only the sources' declared columns and dimensions, checked
when they load. `cargo test` writes the SQL each built-in metric compiles to
in `crates/analytics/magentos-analytics/tests/golden/`, and CI fails when it
differs from what is committed, so a change to generated SQL is reviewed.

## Reports from runners

The control plane sees claims, renewals, and proposals, not what happens in
between. An agent's runner fills that in with `POST /analytics/v1/events`,
under the agent's own token (the API forwards it like any analytics route):

```json
{"events": [
  {"id": "<uuid>", "type": "phase", "task_id": "<uuid>", "lease_epoch": 2,
   "phase": "harness", "started_at": "…", "ended_at": "…", "succeeded": true},
  {"id": "<uuid>", "type": "phase_started", "task_id": "<uuid>", "lease_epoch": 2,
   "phase": "checks", "started_at": "…"},
  {"id": "<uuid>", "type": "check", "task_id": "<uuid>", "lease_epoch": 2,
   "name": "test", "started_at": "…", "ended_at": "…", "passed": false},
  {"id": "<uuid>", "type": "usage", "task_id": "<uuid>", "lease_epoch": 2,
   "model": "claude-opus-5-5", "input_tokens": 1200, "output_tokens": 300,
   "cache_read_tokens": 0, "cache_write_tokens": 0, "at": "…"}
]}
```

Runners are untrusted, so each report, 1 to 100 per request, is judged on
its own and the answer gives one `outcome` per `id`, in order:

| Outcome | When |
|---|---|
| `accepted` | Recorded |
| `duplicate` | Already recorded under this `id`: sending again is harmless |
| `refused` | Another agent holds the attempt, or the report falls outside its lease, from the claim to its end (or now), give or take two minutes of clock skew. Never send it again |
| `retry` | Analytics has not heard of the attempt's claim yet: send it again later |

Only agent tokens report. An accepted report becomes the CloudEvent
`io.magentos.attempt.phase_reported.v1`, `phase_started.v1`,
`check_reported.v1`, or `usage_reported.v1` (schemas in `docs/events/`),
whose `source` is the agent, recorded with `trust = reported` in
`fact_phase`, `fact_phase_started` (the latest start per attempt),
`fact_check_run`, or `fact_usage`. A `phase_started` report says which phase
an attempt is in while it runs; its `phase` report follows when it ends. A
`usage` report counts the tokens since the attempt's previous one, so
runners send them as a round goes and the cost of a running attempt grows
with it. A service older than `phase_started` refuses a whole request that
carries one, so runners send those in requests of their own and stop when
they are refused. The same types arriving on the bus are dead-lettered, so
nothing passes for observed. Reported facts feed display and cost, never a
decision such as placement (ADR 0004). Erasing an agent pseudonymizes its
reports too, `source` included.

## OpenTelemetry

`POST /analytics/v1/otlp/v1/metrics` receives OTLP/HTTP metrics in OTLP's
**JSON** encoding (`Content-Type: application/json`); protobuf is answered
`415` for now. Point an exporter at `<API>/analytics/v1/otlp` with an agent's
token, for example an OpenTelemetry Collector's `otlphttp` exporter with
`encoding: json`:

```yaml
exporters:
  otlphttp/magentos:
    metrics_endpoint: https://magentos.example/analytics/v1/otlp/v1/metrics
    encoding: json
    headers: { authorization: "Bearer ${env:MAGENTOS_AGENT_TOKEN}" }
```

- Only agent tokens send points, which belong to the agent's project. Each
  export becomes one CloudEvent from the agent,
  `io.magentos.telemetry.points_reported.v1`, applied as `reported`, so the
  bus may not carry it. Its id derives from what it holds: an exporter
  retrying an export records it once.
- Kept: gauges, and sums and histograms with **delta** temporality (a
  histogram as its sum and count; set
  `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta`). Not kept, and
  counted in the answer's `partialSuccess`: cumulative points, exponential
  histograms, summaries, and points older than a day or ahead of the clock.
  An export carries at most 1,000 points.
- A point keeps its instrument's name and unit, the resource's
  `service.name`, and at most 16 of its attributes as text (256 characters
  each). Attributes are kept but are not dimensions; erasure rewrites the
  identifiers they hold in raw events, not in `fact_point.attributes`, so
  exporters should not put people's data there.
- The `points` source is cut by `project`, `agent`, `harness`, `model`,
  `name`, `unit`, `kind`, `service`, and `trust`, and measures `value` and
  `count`. The built-in `point.sum` and `point.count` read every instrument:
  filter or group them by `name`, or define a metric per instrument.
- Points are deleted after `MAGENTOS_ANALYTICS_POINT_RETENTION_DAYS`, raw
  events included, so a rebuild of the `points` projection keeps only that
  window.

The runner does not forward its harness's telemetry yet: the harness runs
without a Magentos token.

### Runner host availability

`io.magentos.runner_host.availability_reported.v1`, which the control plane
records when a runner host's availability changed (see
[API.md](API.md#runner-hosts)), becomes one row of `fact_availability` per slot:
its agent, the agent's project (which the control plane adds), `state` `busy`
or `idle`, the task, and `busy_until`. Each row is visible in its agent's
project only, and every row is `reported`: the runner said so, and placement
never rests on it alone.

The `availability` source is cut by `project`, `agent`, `harness`, `model`,
`host`, `state`, and `trust`. `slot.reports` counts the slot states reported and
`slot.busy_share` is the share that were busy, each report counting once per
slot: a host whose slots stay busy reports nothing new until one frees.
It is not exported to Parquet yet; the `bi.availability` view reads it.

## Cost

Usage is costed at the price of its model in force when it happened, in US
dollars per million tokens: `input`, `output`, `cache_read`, and
`cache_write`. The `usage` view names the `price_id` it used and the
`cost_usd`; usage of a model without a price has neither and adds nothing
to `usage.cost`.

Prices are versioned by the moment they apply from, so a new price never
rewrites past costs. The service ships list prices for Claude models
(`src/pricing.toml`) and writes them at startup; harnesses do not say which
cache TTL they wrote, so cache writes use the 5-minute price, and Claude
Haiku 5.5 is priced for prompts up to 100K tokens. Administrators and the
operator add their own, such as a negotiated or partner rate, which wins over
a built-in price from the same moment:

```bash
magentos analytics prices
magentos analytics set-price claude-opus-5-5 --from 2026-12-01T00:00:00Z \
  --input 3.2 --output 16 --cache-read 0.16 --cache-write 4
```

That is `POST /analytics/v1/prices` with a `PriceDefinition`; `GET
/analytics/v1/prices` lists them for anyone who reads analytics. Defining the
same price again answers the recorded one; another price for the same model
and moment is a `409 CONFLICT`, since usage may already be costed with it:
define it from a later moment instead.

## Estimates

`GET /analytics/v1/estimates/{name}?project=…&repository=…&agent=…` answers
a distribution, tagged by its `family`, so a caller such as a planner can sample from it (Thompson
sampling) rather than trust one value:

| Estimate | Distribution | Facts |
|---|---|---|
| `attempt_duration` | `log_normal` (`mu`, `sigma` of the logarithm of seconds from claim to end) | observed attempts |
| `attempt_success` | `beta` (`alpha`, `beta`: integrated, other endings, plus one each) | observed attempts |
| `attempt_cost` | `empirical` (`mean`, `p10`, `p50`, `p90` dollars per attempt) | reported usage, costed |

The estimate starts at the narrowest `level` the query allows
(`agent_repository`, then `repository`, `project`, and `all` the caller may
read) and widens until it rests on 5 attempts. Recent facts count more: a
fact weighs half as much every 14 days (`half_life_days`), and
`effective_samples` sums those weights. Duration and success rest on
observed facts only, so what a runner reports never sways a decision;
`trust` says which the estimate rests on. With no fact at all, success is
the uniform prior `beta(1, 1)` and the others have no `distribution`. An
agent's estimates come from its own project only.

```bash
magentos analytics estimate attempt-duration --repository <id> --agent <id>
```

Services use `AnalyticsClient::estimate(name, &query, max_lag)`, which keeps
each answer for its TTL and gives `None` when analytics is away or lags more
than `max_lag`. Consumers that would rather be told learn from
`io.magentos.analytics.estimates.updated.v1` (see "Events analytics
publishes"): after each attempt that ends in a project, at the next
evaluation, it carries the project's duration and success estimates.

### Defining a metric through the API

Administrators and the operator define metrics without a deployment, with
`POST /analytics/v1/metrics`: a `MetricSpec`, the JSON of one `[[metrics]]`
entry, and optionally the one `project` that sees it.

```bash
magentos analytics define expired.toml              # one [[metrics]] entry, without the header
magentos analytics define expired.toml --project <id>
```

- A metric may not take the name of a built-in or deployment-configured one
  (`409 CONFLICT`), and it is checked against its source like any other
  (`400 VALIDATION_FAILED`).
- Its cost is planned before it is recorded: the planner's estimate of its
  reference query (the last 90 days by day, grouped by its source's first
  three dimensions) must stay under the budget, 5,000,000 planner units by
  default, or the definition is refused with `422 QUERY_TOO_EXPENSIVE`.
- Each change adds a version and never rewrites one; queries and
  `GET /analytics/v1/metrics` read the latest. The same definition again
  answers the current version with `200`, so it needs no idempotency key.
- A project's metric is seen by that project's agents and by the deployment,
  by no one else. A stored metric that stops checking after a source changes
  is left out of the catalog, with a warning in the service's log.

### Loops

`fact_attempt_loop` records the loop each attempt ran (projection
`attempt_loops`, from `io.magentos.task.loop_selected.v1`).
`GET /analytics/v1/loops/recommend?project=&repository=` returns, per loop, the
attempts that ended, the Beta of the chance they were integrated, and whether
that is `sufficient` (5 attempts), at the narrowest scope that has enough. The
control plane samples among them when it pins a loop (see
[LOOPS.md](LOOPS.md)); `AnalyticsClient::recommend_loops` returns `None` when
analytics is away or lags.

## Alerts and SLOs

An alert rule reads one metric over a window ending now, as its project (or
the deployment, without one) would query it, and fires when its condition
holds:

| `condition.kind` | Fires when |
|---|---|
| `threshold` | The value is above `above`, or below `below` |
| `burn_rate` | A service level objective, on a ratio metric of good facts: the error budget (`1 - objective`) burns at `factor` times the sustainable rate or faster, over the window **and** over its last twelfth, so a spike that is over does not fire |
| `baseline` | The value moved by `change` (relative: `0.5` is a rise of half, `-0.5` a fall of half) from its value over the `baseline_days` before the window |

```toml
# attempts-slo.toml
name = "attempts.slo"
description = "95% of attempts succeed."
window_minutes = 360
condition = { kind = "burn_rate", metric = "attempt.success_rate", objective = 0.95, factor = 6.0 }
# project = "<id>"       # watch one project; without, every project at once
# filters = [{ dimension = "repository", op = "eq", values = ["<id>"] }]
```

```bash
magentos analytics define-alert attempts-slo.toml
magentos analytics alerts                         # each rule and where it stands
magentos analytics remove-alert attempts.slo
```

- `POST /analytics/v1/alerts` and `DELETE /analytics/v1/alerts/{name}` are
  for administrators and the operator; `GET /analytics/v1/alerts` lists the
  rules a caller may see: an agent sees its project's and the deployment's.
- A rule is checked when defined: its metric and filters as a query, a burn
  rate on a ratio metric over an hour or more, a window of 5 minutes to 30
  days. Each change adds a version; the same rule again answers the current
  one with `200`. A new version keeps the state, so a firing rule whose new
  threshold no longer holds resolves at the next evaluation.
- Every `MAGENTOS_ANALYTICS_EVALUATE_SECONDS`, each rule is evaluated. Only a
  change of state is announced: `io.magentos.analytics.alert.fired.v1`, then
  `alert.resolved.v1`, with `slo.breached.v1` after a burn rate's `fired`.
  The state and its events are written in one transaction, so an event is
  published exactly when the state changed. A rule that cannot be evaluated,
  such as one whose metric was redefined away, keeps its state, with a
  warning in the log.
- Rules read whatever their metric reads: an alert on a `reported` metric
  (usage, checks) is for display, like the metric.

## Live

`GET /analytics/v1/live` (through the API, like every route here) is a
stream of server-sent events: a snapshot of what is going on now when it
opens, then another whenever it changes, as `io.magentos.analytics.live.v1`
events carrying a `LiveSnapshot`. Agents, administrators, and the operator
follow it, each within the projects it may read, row-level security
included; members may not.

| Field | What it holds |
|---|---|
| `running`, `running_total` | Attempts claimed and not ended, longest-running first (200 at most), with their last lease renewal, `silent` when neither claim nor renewal is less than two minutes old, the phase their runner last said it started, and the tokens and cost reported so far |
| `queues`, `waiting_total` | Tasks waiting for a claim now, per repository (100 at most), with the oldest wait |
| `slots` | Runner slots as their hosts last reported them: `busy`, `idle`, and `stale` (busy past their reservation), on `hosts` hosts |
| `recent` | The last 15 minutes, every minute included: attempts claimed, ended, and integrated, and the cost of the tokens reported |
| `alerts` | The rules firing now |
| `freshness` | As for queries |

How fresh: the pipeline commits an event about a second after the bus or a
runner delivers it, and a trigger then notifies
`magentos_analytics_live` (`pg_notify`). One listener per process wakes its
streams, which take their snapshot themselves: a stream sends at most one
per second, reads again every 15 seconds even when nothing is announced (a
lost notification delays a snapshot, never loses one), and sends nothing
when the snapshot says the same. A stream lasts five minutes, then the
client reconnects and is authorized again. Every replica serves every
stream.

The same notifications evaluate the alert rules whose window is an hour or
shorter, at most every five seconds, so they fire within seconds of the
facts; the others keep the `MAGENTOS_ANALYTICS_EVALUATE_SECONDS` timer, as
do estimates. A rule that starts or stops firing wakes the streams too.

The facts behind it are derived like the others: lease renewals in
`fact_attempt_renewal` (the `attempts` projection, version 3), phase starts
in `fact_phase_started` (the `reports` projection, version 2), and the
views `running`, `waiting_now`, and `slots_now`, all under the same
row-level security as their attempts. Upgrading rebuilds both projections
on first start.

```bash
magentos analytics watch          # a summary, redrawn on each snapshot
magentos analytics watch --json   # one snapshot per line
```

`magentos_client::ApiClient::analytics_live_stream` follows it with
reconnection; the console's Insights page and the TUI's Analytics view show
it, and fall back on their usual polling when it is refused.

## Events analytics publishes

The service writes its own events to an outbox in the transaction of the
change they announce, and publishes them to the control plane's stream as
the identity service does: claimed in batches, published outside any
transaction, with the JetStream message id `analytics-<aggregate id>-<sequence>`
so a publisher that stops midway is not published twice. Their `source` is
`/io.magentos/analytics`; their schemas are in `docs/events`.

| Type | Aggregate | When |
|---|---|---|
| `io.magentos.analytics.alert.fired.v1` | `alert_rule` | A rule's condition started to hold |
| `io.magentos.analytics.alert.resolved.v1` | `alert_rule` | It stopped holding |
| `io.magentos.analytics.slo.breached.v1` | `alert_rule` | A burn rate fired, with the ratio and both burn rates |
| `io.magentos.analytics.estimates.updated.v1` | `project` | An attempt ended in the project since its estimates were last published |

Without `MAGENTOS_NATS_URL`, events wait in the outbox until it is set.

## Exports

With `MAGENTOS_ANALYTICS_EXPORT_URL` set, the service writes the facts every
hour as Parquet files (Snappy-compressed), one per dataset and day, for
warehouses and notebooks:

```text
<prefix>/manifest.json
<prefix>/attempts/day=2026-11-02/data.parquet
<prefix>/changes/day=2026-11-02/data.parquet
...
```

- The datasets are the query views: `attempts` and `changes` by the day they
  ended (finished ones only), `phases` and `checks` by the day they ended,
  `usage` and `points` by the day they happened. Identifiers are strings,
  times microseconds in UTC.
- A day is exported once it is over and `MAGENTOS_ANALYTICS_EXPORT_DELAY_HOURS`
  has passed, so late events have arrived; it is not exported again when a
  later event changes it. An erasure writes every partition exported before
  it again, so no copy keeps an erased identifier, but copies taken from the
  bucket meanwhile are the reader's to erase.
- `manifest.json` lists each dataset's columns and types, and each
  partition's key, rows, bytes, SHA-256, and when it was written; it is
  written after the partitions, so a reader that follows it never meets a
  partial file.
- S3 credentials come from the usual variables: `AWS_ACCESS_KEY_ID`,
  `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, and, for MinIO or another
  S3-compatible store, `AWS_ENDPOINT` and `AWS_ALLOW_HTTP=true`.
- Exports hold every project: the bucket is for the deployment's operators,
  who decide who reads it. A round writes at most 50 partitions per dataset,
  so a long history is caught up over several hours.

## BI access

BI tools read the facts directly through the `bi` schema: `bi.attempts`,
`changes`, `phases`, `checks`, `usage`, `points`, `projects`,
`repositories`, and `agents`. Row-level security limits them as it limits
the service's queries, by grant:

```bash
# A login of your own, then the projects it reads (or none: every project)
psql -c "CREATE ROLE metabase LOGIN PASSWORD '...'"
magentos-analytics bi grant metabase <project-id>
magentos-analytics bi grant auditors              # every project
magentos-analytics bi list
magentos-analytics bi revoke metabase <project-id>
```

- A grant records the role and project in `bi_grants`, with the change
  log, and makes the role a member of `magentos_analytics_bi`, which may
  read the views; revoking a role's last grant takes the membership back.
- A login reads the projects granted to any role it is a member of.
  Superusers, roles that bypass row-level security, and the service's own
  roles are refused: no grant would limit them.
- The settings the service's reader states its caller's scope with
  (`magentos.scope`, `magentos.project_id`) count only for that reader, so
  a BI login that sets them itself gains nothing.
- The `bi` views follow the query views: a column added there appears in
  `bi` after the next migration recreates the view.

## From the command line

`magentos analytics` asks through the API, with the CLI's credential:

```bash
magentos analytics metrics                       # what a query may name
magentos analytics query attempt.success_rate attempt.duration_p50 \
  --by repository --grain day --since 30d --table
magentos analytics query attempt.ended --by outcome \
  --filter harness=claude-code,codex --filter outcome!=released
magentos analytics freshness
magentos analytics watch                         # what is going on now, see Live
```

The range ends on the next full hour unless `--to` says otherwise, and starts
`--since` before it (`24h`, `7d`, `4w`; `7d` by default) or at `--from`, so
default queries read the hourly rollups. Without `--table`, the answer is the
service's JSON. `magentos_client::ApiClient` offers the same calls:
`analytics_metrics`, `analytics_query`, and `analytics_freshness`.

## From other services

Services call analytics directly, not through the API, with
`magentos_analytics_client::AnalyticsClient` and an access token the service
accepts:

```rust
let analytics = AnalyticsClient::new(url, token).with_ttl(Duration::from_secs(30));
match analytics.query(&query, Duration::from_secs(60)).await {
    Some(result) => { /* decide with the facts */ }
    None => { /* do what the service did before analytics */ }
}
```

An answer is kept for the TTL (30 seconds by default), so a caller asking
every few seconds reaches the service once per period. `None` means there is
nothing to rely on: the service is unreachable or refuses, or its ingestion
lags more than the caller's limit. A caller must always have a way to work
without an answer; the architecture test keeps every crate but this client
from depending on analytics.

## Rollups

Hourly rollups hold, per hour and per combination of dimensions, how many
attempts or changes there were, and the sum, count, least, and greatest of
each duration. Counts, sums, averages, extremes, and ratios add up from them
exactly at any grain, so a query whose range starts and ends on the hour
reads them instead of every fact; percentiles always read facts.

A fact that changes marks its hours dirty, and the service recomputes dirty
hours every `MAGENTOS_ANALYTICS_ROLLUP_SECONDS`. Until then, a query reads
those hours from facts and the others from rollups, in one statement: an
answer is as current as the facts, rolled up or not. Tests compare every
rollable metric both ways, before, during, and after a refresh, and after a
rebuild, which marks every rolled-up hour dirty.

The queue is an hourly series of its own: the tasks waiting for a claim at
the end of each hour, per repository, from the first hour a task waited.
A task waits from its creation, the release or lapse of an attempt, or a
requeue, until its next claim or its deletion. A claim recorded late
recomputes the hours it changes at the next refresh.

A repository moved to another project keeps its earlier hours under the old
project in the rollups until a rebuild (`magentos-analytics rebuild
attempts`).

## Who reads what

Callers present the identity service's access tokens, or a credential it
exchanges. The operator and administrators read every project; an agent reads
its own project; other people read nothing until organisation roles say which
projects are theirs. A [service key](IDENTITY.md#service-keys) with the scope
`io.magentos.analytics.read`, such as the worker's placement planner's, reads
every project and does nothing else: queries, the catalog, freshness, and
estimates, never a definition, an alert rule, a price, or a report.

| Route | Answer |
|---|---|
| `GET /analytics/healthz` | `204` while the process runs |
| `GET /analytics/readyz` | `204` while the database answers |
| `GET /analytics/v1/freshness` | `as_of` and `lag_seconds` of the newest event applied |
| `GET /analytics/v1/metrics` | Every metric a query may name, with its unit and dimensions |
| `POST /analytics/v1/query` | Metrics by dimensions over time (below) |
| `GET /analytics/v1/alerts` | The alert rules the caller may see, and where each stands |

## Database

Two kinds of tables live in `magentos_analytics`
(`migrations/analytics/`):

- state people change (metric definitions, prices, alert rules), with the
  `record_change` trigger and the change log, as in the other services;
- derived data (raw events, facts, rollups, projection positions), rebuilt
  from events and written by the pipeline only, without the trigger.

Writes open with `magentos_analytics::db::begin_change`. Tests take
`#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]`.

The consumer's tests run against a real NATS server only when
`MAGENTOS_TEST_NATS_URL` names one with JetStream, as CI does; otherwise they
pass without checking anything:

```bash
docker compose up -d postgres nats
MAGENTOS_TEST_NATS_URL=nats://127.0.0.1:4222 cargo test -p magentos-analytics
```
