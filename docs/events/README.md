# Event payload schemas

The control plane publishes every recorded event to NATS JetStream as a
CloudEvent (see [API.md](../API.md) and `magentos_contracts::EventEnvelope`).
This folder holds the JSON Schema of the `data` of each event whose payload is
typed, one file per event type: `<type>.schema.json`.

`cargo test` writes these files from the Rust contracts
(`magentos_contracts::task_events`), and CI fails when they differ from what is
committed, so every change to an event's shape is reviewed here.

## Compatibility

- A field may be **added** to a version: optional, and absent from events
  recorded before it. Consumers must ignore fields they do not know.
- Removing, renaming, or retyping a field needs a **new version** of the event
  type (`.v2`), recorded beside the old one until no consumer reads it.
- Delivery is at least once and unordered: apply an event once per `id`, and
  order an aggregate's events by `sequence`.

## Task lifecycle

An attempt opens with `io.magentos.task.claimed.v1` and closes with
`released`, `lease_expired`, or the end of its change (`completed`, `failed`,
or `requeued` with `requeued_by: "change"`), all naming its `lease_epoch`.
When two close the same attempt, the first one counts.

## Reported by runners

`io.magentos.attempt.phase_reported.v1`, `phase_started.v1`,
`check_reported.v1`, and `usage_reported.v1` never travel on the bus: an agent's runner sends them to
the analytics service (`POST /analytics/v1/events`, see
[ANALYTICS.md](../ANALYTICS.md#reports-from-runners)), which turns each into a
CloudEvent whose `source` is the agent's resource name. They are `reported`
facts: the control plane did not witness them, and no decision rests on them.
Their schemas come from `magentos_contracts::analytics`.
`io.magentos.telemetry.points_reported.v1` is the same kind of event, made
by the analytics service's OTLP receiver from one export of OpenTelemetry
metric points.

## Runner hosts

`io.magentos.runner_host.registered.v1` carries a host as `GET
/v1/runner-hosts/{host_id}` returns it, with the `agent_id` that registered
it. `io.magentos.runner_host.availability_reported.v1` is recorded when a
host's reported availability changed: its slots, each with its agent's
`project_id`, the free capacity, and the warm repositories. Both are
reported by an untrusted runner, through the API.

`io.magentos.task.reserved.v1` is recorded when the planner reserves a task
for an agent's slot, or moves the reservation: the agent, its host, the policy
version, and the placement's cost, term by term. A renewal emits nothing.

`io.magentos.project.placement_policy_set.v1` carries each new version of a
project's [placement policy](../PLACEMENT.md), as the API returns it, with
the operator who set it.

`io.magentos.skill.created.v1`, `.updated.v1`, `.approved.v1`, `.deleted.v1`,
`.assigned.v1` and `.unassigned.v1` carry a [skill](../SKILLS.md)'s name,
version and content hash with the operator, never its text.
`io.magentos.skill.delivered.v1` is queued when the control plane hands a task's
skills to the agent holding its lease: the task, the lease epoch, and each
skill's name, version and scope. It says what was handed over, not that the
agent read it.
`io.magentos.guardrail.set_changed.v1` carries each new version of a scope's
[guardrails](../GUARDRAILS.md), as the API returns it, with the operator who
set it. `io.magentos.guardrail.evaluated.v1` is queued each time guardrails
judged a task at a moment (`propose` or `integrate`): the task, the version of
each scope's guardrails, the verdict, and every node's result by its path in
the tree. It holds no changed path and no file content.
`io.magentos.verification.settings_changed.v1` carries each new version of a
scope's [verification settings](../adr/0009-agents-review-and-test-changes.md),
as the API returns it, with the operator who set it.
`io.magentos.change.test_recorded.v1` carries each report of a test (`done`
marks the last): the change, task and agent, the commit, `isolation`
(`container` or `worktree`), and every check with its status. A running test
reports several times. `io.magentos.change.agent_reviewed.v1` carries an
agent's review: `approved` and its `findings`. Both are filed under the change
and wake the integration worker.

## Published by analytics

`io.magentos.analytics.alert.fired.v1`, `alert.resolved.v1`,
`slo.breached.v1`, and `estimates.updated.v1` come from the analytics
service's outbox, with `source` `/io.magentos/analytics`, on the same stream
as the control plane's events (see
[ANALYTICS.md](../ANALYTICS.md#events-analytics-publishes)). Their schemas
come from `magentos_contracts::analytics`.

