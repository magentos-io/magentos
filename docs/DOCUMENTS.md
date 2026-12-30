# Versioned documents

Settings that people edit at runtime (the duty matrix, flows, limits,
blueprints, feature briefs, and a person's preferences) are **documents**
(ADR 0021). A document has a
`kind`, a scope, and a `name` (`default` for kinds with one per scope).

| Route | What |
| --- | --- |
| `GET /v1/documents/{kind}?scope=&id=` | The documents of a kind that a scope holds. |
| `GET /v1/documents/{kind}/{name}` | The head: revision, status, `enforced`, content hash, document. |
| `PUT /v1/documents/{kind}/{name}` | Save. Needs `Idempotency-Key`. Body `scope`, `document`, optional `expected_revision`, `enforced`, `reason`. An equal document makes no revision; a stale `expected_revision` is `409`. |
| `GET .../revisions?before=&limit=` | History, newest first. |
| `GET .../revisions/{revision}` | One revision with its document. |
| `GET .../diff?from=&to=` | JSON-pointer changes between two revisions. |
| `POST .../rollback` | Restore a revision as a new revision. It is checked against today's rules. |
| `POST .../status` | Approve the latest revision or send it back to draft (`revision` must be the head). |
| `GET /v1/documents/{kind}/proposals` | Open proposals. |
| `POST .../proposals`, `POST /v1/documents/proposals/{id}/answer` | Propose a revision; accept (as the next revision, refused if the head moved) or reject. |

Writes need `io.magentos.document.manage` at the scope; reads need
`io.magentos.catalog.read`. Only approved documents count for scopes below:
`GET .../layers` lists the approved heads from the deployment down to the
scope. A scope that sets `enforced` locks the document against the scopes
below it, and a narrower scope may only narrow (each kind defines how). Briefs
are never enforced.

## Loops

The `loop` kind holds what one attempt does; a loop named `selection` says which
loop a task gets. Both are documents like the others (see [LOOPS.md](LOOPS.md)).

## Preferences

Kind `preferences`, name `default`, at the **user** scope (ADR 0022): a person's
defaults (`default_flow`, `default_repository_id`, `notify.on_approval`,
`notify.on_decision`, `notify.on_split_proposal`). They choose among what the
person may already do and grant or limit nothing, so they are never enforced and
need no approval: a save is approved at once. Only `preferences` is kept at the
user scope. A person reads and writes their own with `GET` and `PUT
/v1/me/preferences` (`Idempotency-Key` on the `PUT`; body `document`, optional
`expected_revision`); they need no grant for their own layer, and nobody else
edits it without `io.magentos.document.manage` over the tenant. Agents cannot
reach the route.

Events: `io.magentos.document.revised.v1`, `status_changed.v1`, `proposed.v1`,
`proposal_answered.v1`.
