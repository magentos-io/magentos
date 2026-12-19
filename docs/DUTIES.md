# Duties and the duty matrix

An agent has a **duty**: what it does in a flow. `developer` is the default;
the others a deployment starts with are `orchestrator`, `architect`,
`planner`, `composer`, `tester`, and `reviewer`. A person with
`io.magentos.document.manage` chooses it, at registration
(`magentos agents create --duty planner`, `magentos enroll ... --duty planner`)
or later (`PATCH /v1/agents/{id}` with `duty`). Registering an agent with the
default duty needs nothing more than before.

## What a duty allows

The **duty matrix** says which kinds of task each duty may claim and which
capabilities it holds beyond what every agent has. It is a versioned document
(kind `duty_matrix`, name `default`; see `docs/DOCUMENTS.md`), so every scope
edits it at runtime and every change has a history, a diff, and a rollback.

| Duty | Claims | Capabilities |
| --- | --- | --- |
| `developer` | `work` | none |
| `tester` | `test` | none |
| `reviewer` | `review` | none |
| `architect` | `design` | `io.magentos.task.split` |
| `planner` | `plan` | `io.magentos.task.split` |
| `composer` | `design` | none |
| `orchestrator` | `orchestrate` | `io.magentos.task.split`, `io.magentos.flow.advance` |

`test` and `review` tasks also need the agent to offer the matching role tag
(`io.magentos.agent.label.role.test|review`), as before; the tag still adds
those kinds to any duty. A `discussion` goes to the agent a person assigned it
to, whatever its duty. A duty the matrix does not know claims nothing.

`tasks/next` offers an agent only tasks of its duty's kinds, and claiming one
by id refuses the others (`409`). A task of a read-only kind (`discussion`,
`design`, `plan`, `orchestrate`) accepts no change proposal.

## Scopes

The deployment's document replaces the built-in matrix, entry by entry; each
scope below, organization, project, repository, can only **take away** from what
the scopes above allow, and may define duties of its own. A save that would give
a duty a kind or capability an outer scope refused is rejected. A scope can set
`enforced`, which locks the document against the scopes below it. Only
**approved** documents count, and a stored document that no longer validates is
ignored, which can only narrow.

## The hard floor

Whatever a document says: a duty names only capabilities that agents can be
granted at all (never `document.manage` or kit management), and the read-only
duties `orchestrator`, `architect`, `planner`, and `composer` never claim
`work`.
