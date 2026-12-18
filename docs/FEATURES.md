# Assisted feature creation

A **feature** is a goal too big for one task. Agents shape it into a reviewed
plan before anything is built, and nothing becomes a task until a person
approves. The plan lives in a versioned **feature brief** (kind
`feature_brief`, see `docs/DOCUMENTS.md`), so every pass has an author, a
reason, a diff, and a rollback.

```text
goal -> composer -> architect -> (a person answers) -> planner -> review -> materialize
```

- The **composer** (duty `composer`) structures the goal: title, goal, scope,
  non-goals, acceptance criteria.
- The **architect** (duty `architect`) adds the decisions the work needs, each
  with its options (summary, trade-offs, recommended), a class, and a
  confidence.
- The **planner** (duty `planner`) sizes and orders the tasks (`tasks`, each
  with `depends_on`).

Agents never write a document: they **propose** a revision
(`POST /v1/documents/feature_brief/{name}/proposals`) and a person accepts it.
`assist.enabled` in the limits must be on (it is off by default); a deployment
without agents uses the same brief by hand.

## What an agent decides alone

Each decision has a `class`. The limits (`docs/SUBTASKS.md`) give each class a
level: `autonomous`, `recommend_proceed`, `ask`, or `ask_always`. An agent's
word is not enough: the server also reads the paths the decision and the tasks
name (migrations, contracts, manifests and lockfiles, CI and `.magentos.toml`,
anything about auth, secrets, access, or crypto), the declared confidence
against `min_confidence`, the number of options against
`max_options_before_asking`, and the size of the plan against the subtask caps,
and the **strictest wins**. A decision declared `autonomous` that touches a
migration still asks.

## From brief to tasks

`POST /v1/features/{name}/answer` (a person) answers one decision and saves the
next revision as a draft. `POST /v1/documents/feature_brief/{name}/status`
approves a revision. `POST /v1/features/materialize` with
`{"repository_id", "scope", "name", "revision", "base_sha"}` creates a root task
and its subtasks (with their dependencies) in one idempotent step, pinned to
that revision, and answers with the ids and the limits revision that applied.
It refuses while:

- the revision is not the latest or not approved;
- a decision that asks has no answer from a person (an agent's answer does not
  count for `ask` and `ask_always`);
- a decision has no answer at all;
- agents took more decisions alone than `max_autonomous_decisions_per_feature`;
- the plan has more tasks than a task may have subtasks.

Silence never approves: a question that waits stays held.

Events: `io.magentos.feature.materialized.v1`, and the document events of the
brief.
