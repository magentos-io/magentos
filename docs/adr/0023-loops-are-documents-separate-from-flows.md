# Loops are documents, separate from flows

A flow (ADR 0021) says which tasks a goal goes through and which duty does
each. What one attempt does once an agent holds the lease was fixed in the
runner: the harness, the repository's checks, `fix_rounds` more rounds, then
publish or release. Operators could watch and message an attempt but not pause
it, gate it, change it, or give a small task a lighter one.

## Decision

An attempt's behaviour is a versioned document of its own kind, `loop`, not a
kind of flow. A flow step creates a *task* that another agent claims, across
sessions; a loop is *inside* one lease. They share the document mechanism
(history, diff, rollback, approval, scope narrowing, enforcement) and the
editor shell, and nothing else.

A loop is an ordered list of declarative modules (`harness`, `checks`) with
gates, bounded returns, and adaptations. Modules hold no commands: the runner
is untrusted and runs only what its own configuration already permits. The
built-in `standard` loop reproduces the old behaviour and takes `fix_rounds`
from `.magentos.toml`, so no configuration breaks.

The claim pins the loop revision to the lease epoch (`attempt_loops`), so
editing a document never changes an attempt in flight, and records why it was
chosen (`io.magentos.task.loop_selected.v1`). The choice is policy first (a
`selection` document: `pin`, `forbid`, rules by kind, tag, size, priority),
then analytics when deployed: Thompson sampling among the loops policy allows,
from each loop's own outcomes. Without analytics, the rules and the default
decide. People steer a running attempt through one idempotent route, applied
at module boundaries; an agent cannot edit its own loop.

## Consequences

Loops can be tuned and compared by evidence, per scope, with the history every
document has. A gate or a pause costs nothing while the lease keeps renewing,
and is bounded by a maximum wait. The runner interprets two module kinds only;
a new kind is a contract change and a runner release.
