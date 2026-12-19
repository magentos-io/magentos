# Flows and blueprints

A **flow** is the list of steps a goal goes through. It is a versioned
document (kind `flow`, one per name and scope, see `docs/DOCUMENTS.md`):

```json
{ "steps": [
  {"id": "design", "duty": "architect", "kind": "design", "title": "Design: {title}"},
  {"id": "plan", "duty": "planner", "kind": "plan", "gate": "approval"},
  {"id": "build", "duty": "developer", "kind": "work", "gate": "approval",
   "on_failure": {"action": "retry", "max": 3}}
] }
```

Each step names the duty that does it and the kind of task it creates
(`design`, `plan`, `orchestrate`, or `work`; tests and reviews of a change stay
with the verification settings). `gate: approval` makes a person approve before
the step starts. `on_failure` is `stop` (default), `retry` (2 to 5 tries in
all), or `back` to an earlier step.

## Running a flow

`POST /v1/tasks/{task_id}/flow` with `{"flow": "design-plan-build"}` runs a flow
on a task that is not a subtask. The flow is the nearest approved document of
that name above the task, unless an outer scope locked one (`enforced`), then a
built-in flow of that name. The run **pins** the document, so editing a flow
never changes a run in flight. Every step's duty must be able to claim its kind
under the duty matrix (`docs/DUTIES.md`), or the start is refused; a flow that
stops fitting the matrix later stops the run (`io.magentos.flow.blocked.v1`)
and never starts a step no duty could take.

The root task becomes a container: each step creates a task under it, marked
as requiring its duty (agents offer their duty as the label
`io.magentos.agent.label.duty.<duty>`). A `work` step whose root already has
subtasks, for example from a split, is done when they are. A sweep in the
worker advances runs whose step ended, so it does not matter which path
completed a task: success starts the next step (or waits at a gate), failure
follows `on_failure`, and when the last step ends the root completes.

- `GET /v1/tasks/{task_id}/flow`: the run (`step`, `step_id`, `attempt`,
  `status` of `running`, `waiting_approval`, `completed`, `stopped`, the flow
  revision it pinned, and the current step's task).
- `POST /v1/tasks/{task_id}/flow/approve`: approves the step the run waits for.

Events: `io.magentos.flow.started.v1`, `step_advanced.v1`, `blocked.v1`,
`finished.v1`.

## Blueprints

`GET /v1/blueprints` lists the documents a deployment starts from: the flows
`solo`, `plan-build`, `design-plan-build`, and `feature`; the duty matrix
`default-duties`; and the limits presets `strict`, `balanced`, and
`autonomous`. Installing one is saving its document at a scope with
`PUT /v1/documents/{kind}/{install_as}`: a flow under its own name, the duty
matrix and the limits under `default`, the one consumers read; it arrives as a draft that a
person approves, and from then on it is the scope's own document, with a
history, that can be edited, locked, and rolled back. The catalog does not
change, so an installed document can be compared with it.
