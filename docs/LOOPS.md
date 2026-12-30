# Loops

A **loop** is what one attempt does once its agent holds the lease. It is a
versioned document of kind `loop` (see [DOCUMENTS.md](DOCUMENTS.md)): history,
diff, rollback, approval, proposals, `enforced`, and narrowing all work as they
do for flows. A [flow](FLOWS.md) step creates a *task* for an agent with a
duty; a loop is what that agent's *attempt* does.

## Shape

An ordered list of **modules**. A module is declarative: it holds no command.

| Field | Meaning |
| --- | --- |
| `id` | Unique in the loop (lower-case words, at most 32). |
| `kind` | `harness` (run the harness) or `checks` (run the repository's `[[checks]]`). The first module is a `harness`. |
| `gate` | `auto` (default) or `approval`: a person approves before it starts. |
| `on_failure` | `stop` (default; the task is released) or `back` to an earlier module, at most `max` times (0 to 10). |

`standard` reproduces what every attempt always did: `work` (harness), then
`verify` (checks) that goes back to `work` up to `fix_rounds` times. The
built-in `standard` takes `fix_rounds` from `.magentos.toml`, so no
configuration breaks.

## Scopes

An inner scope may add modules and gates and lower caps; it may not remove a
module, change its kind, drop a gate, raise a cap on returns, or make a
stopping module go back.

## Pinning

`POST /v1/tasks/next` returns `attempt_loop`: the loop (name, scope, revision,
document) pinned to that lease epoch in `attempt_loops`. Editing the document
afterwards never changes an attempt in flight; a replayed claim returns the
same pin. A loop with revision 0 is a built-in.

## Control inside an attempt

`POST /v1/tasks/{task_id}/control` (capability `io.magentos.attempt.steer`,
idempotency key required) takes the attempt's `lease_epoch` and one command:

| `command` | Effect |
| --- | --- |
| `pause` / `resume` | The attempt stops before its next module, or goes on. |
| `approve` / `reject` (`module`) | Opens or refuses the gate before a module; a refusal releases the task. |
| `edit_loop` (`document`) | Replaces the loop for the modules still to run. It must be valid and keep every gate of the pinned loop; it is recorded as an `io.magentos.task.loop_changed.v1` event. |

`magentos tasks control --task-id <id> pause|resume|approve <module>|reject <module>|loop <file>`.

The decision is stored per lease epoch (`attempt_controls`) and reaches the
runner in its signals (`controls`). The runner checks it at every module
boundary, keeps renewing the lease while it waits, and releases the task
after an hour paused or at a gate. Pausing never interrupts a module that is
running: that stays with `tasks send`.

## Watching

The runner writes each step of the loop as a `runner` line of the attempt's
output that starts with `@loop ` and holds JSON (`LoopEvent`: `module_started`,
`module_ended`, `check_result`, `waiting`, `resumed`, `loop_changed`). The
console's agent panel draws them as the attempt's timeline, with Pause,
Resume, Approve and Reject beside it. `magentos tasks tail` shows them as the
plain lines they are.

## Choosing a loop

A loop document named `selection` says which loop a task gets. It is read at
the claim, from the repository's scopes (an enforced outer one wins):

```json
{
  "pin": null,
  "forbid": ["quick"],
  "default": "standard",
  "rules": [
    {"when": {"tag": "security", "min_description_chars": 1000},
     "loop": "checked-by-a-person", "reason": "security work of some size"}
  ]
}
```

Policy comes first: `pin` wins, `forbid` removes loops from every later
choice, and an inner scope may forbid more but never allow what an outer one
forbids. Then the first rule whose `when` holds (`kind`, `tag`,
`min_description_chars`, `min_priority`), then `default`, then `standard`. A
loop that does not exist is skipped. The claim returns the reasons in
`attempt_loop.reasons`, the server records `io.magentos.task.loop_selected.v1`,
and the timeline shows them.

## Choosing with analytics

Analytics keeps the loop of every attempt (`fact_attempt_loop`, from
`io.magentos.task.loop_selected.v1`) and answers
`GET /analytics/v1/loops/recommend?project=&repository=`: per loop, the attempts
that ended, and the Beta of the chance they were integrated (recency-weighted,
widening from the repository to the project to everything until it has five
attempts). Only observed facts count.

At the claim, the API asks for it with the caller's token, and when two or
more allowed loops answer, one has enough attempts, the choice is
Thompson-sampled among them: each loop draws its chance of success and the best
draw runs, so a loop with little evidence still gets tried. A `pin` always
wins, a forbidden loop is never drawn, and when analytics is not deployed, is
away, or lags more than five minutes, the rules and the default decide. The
reason says what was drawn.

## Adapting while it runs

A loop may carry `adapt` rules: after the attempt went back `after_failures`
times, a person must approve before `gate_before` runs again (the runner waits
as at any gate, reporting `waiting`).

## Not yet

The runner does not yet tell the server that it waits at a gate or has applied
a command, and a loop can only be chosen by name (`standard`).
