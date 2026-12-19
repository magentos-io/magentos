# Versioned documents

Settings that people edit at runtime (the duty matrix, flows, limits,
blueprints, feature briefs) are **documents** (ADR 0021). A document has a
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

Events: `io.magentos.document.revised.v1`, `status_changed.v1`, `proposed.v1`,
`proposal_answered.v1`.
