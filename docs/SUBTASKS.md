# Splitting tasks, and the limits

A task that grows too big, or picks up unrelated work, is split into subtasks
(`parent_task_id`, see `docs/API.md`). `POST /v1/tasks/{task_id}/split` creates
them in one idempotent step: each subtask keeps the parent's repository and
baseline, never outranks it (`priority` is capped at the parent's), inherits
its requirement tags (`io.magentos.task.requires.*`, `excludes`), and may wait
for earlier subtasks of the same request (`depends_on` lists their positions).
The parent becomes a rollup: it is not claimable until its subtasks finish, and
completes with them.

```json
{ "subtasks": [ {"title": "Schema"}, {"title": "API", "depends_on": [0]} ],
  "reason": "too big for one change", "dry_run": false }
```

`dry_run: true` runs every check and returns how the split stands
(`usage`: subtasks, open tasks in the tree, depth, each against its cap, and the
revision of the `limits` document that applied) without creating anything.

## Who may split

- A **person** needs `io.magentos.task.create` on the task. The caps below
  still apply to them.
- An **agent** needs all of: a duty whose entry in the duty matrix holds
  `io.magentos.task.split` (`planner`, `architect`, `orchestrator` by default),
  the lease of a `design`, `plan`, or `orchestrate` task that is the task being
  split or one of its subtasks (`planning_task_id`, `lease_epoch`), and limits
  in `direct` or `propose` mode. In `direct` mode the subtasks are created at
  once. In `propose` mode the same call, with the same checks, records a
  **split proposal** instead and creates nothing: the response carries
  `proposal_id`, and the plan task ends. A person lists proposals with
  `GET /v1/tasks/{id}/split-proposals` and answers one with
  `POST /v1/tasks/{id}/split-proposals/{proposal_id}/answer` (`{"accept": true}`
  creates the subtasks as a split that person made, against the limits as they
  stand then; `false` creates nothing). At most one proposal per task waits at
  a time, and agents cannot answer. In `off` mode nobody but a person splits.

## The limits document

Kind `limits`, name `default`, at any scope (`docs/DOCUMENTS.md`). The
deployment's approved document replaces the built-in limits; each scope below
can only tighten. Defaults:

| Field | Default | Meaning |
| --- | --- | --- |
| `subtasks.mode` | `off` | `off`, `propose`, or `direct`. |
| `subtasks.max_depth` | 2 | Levels of subtasks below a task (ceiling 2). |
| `subtasks.max_children` | 8 | Subtasks one task has. |
| `subtasks.max_tree` | 25 | Open tasks in one tree. |
| `subtasks.max_splits_per_task` | 1 | Splits one task gets. |
| `subtasks.max_splits_per_agent_hour` | 6 | Splits one agent makes per hour. |
| `detection.*` | 40 files, 1500 lines, 4 top-level directories | When a runner decides a change is too big or off scope. |
| `autonomy.*` | see below | How much an agent decides alone. |
| `assist.enabled` | `false` | Whether features may be shaped by agents. |

A refused split says which limit stopped it: `403` when the duty, mode, or
lease is missing, `409` when a cap is reached. Every refused split (not a dry
run) is also recorded as an `io.magentos.task.split_refused.v1` event on the
task, with the `kind` (`forbidden` or `limit`), the reason, and who asked, so
the refusal is audited and counted by analytics (`task.split_refused`).

## What agents decide alone

`autonomy.classes` gives each class of decision a level: `autonomous` (decide
and record why), `recommend_proceed` (decide the recommended option, confirmed
at the review gate), `ask` (a person answers first), `ask_always` (also when
the review gate is off). Defaults: naming and layout autonomous; a choice among
equivalent options recommend-and-proceed; dependencies, data model, public
contracts, scope growth, cross-repository impact, and size over the caps ask;
security and access, and anything irreversible, always ask (a save that lowers
those two is refused). A scope below can only move a class toward asking. An
unlisted class asks. `min_confidence` (0.7), `max_options_before_asking` (3),
`max_questions_per_feature` (5), `max_autonomous_decisions_per_feature` (10),
and `ask_timeout_hours` (24; a question that waits stays held, never
auto-approved) are the numeric thresholds; scopes below can only make them
stricter.
