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

## Not yet

Gates are recorded but the runner does not yet wait on them, and a loop can
only be chosen by name (`standard`).
