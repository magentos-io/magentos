# Every setting is a versioned document

Environments keep a history (ADR 0017), kit settings and guardrails keep
versions by scope, and skills keep a draft/approved status. Each rebuilt the
same things: a counter, a snapshot, a rollback, a check that a narrower scope
only narrows. The duty matrix, flows, limits, blueprints, and feature briefs
would have added five more copies.

## Decision

One component, `versioned documents`, stores them all: a document has a kind, a
scope (deployment, organization, project, repository), and a name. `documents`
holds the head; a trigger writes every head change into `document_revisions` in
the same transaction, so no write path skips the history. A save that equals
the latest adds no revision, a save over a newer revision than the author saw
is refused, and a rollback is a new revision that copies an old one.

Each kind implements `magentos_domain::versioning::Rules` once (what it must
hold, how a scope narrows the ones above) and gets saves, history, diff,
rollback, approval, and proposals for free. A scope may lock a document
(`enforced`) against the scopes below it. Agents never write a document: they
propose a revision and a person with `io.magentos.document.manage` accepts it.
Whatever consumes a document records the revision it used, so "why was this
allowed" stays answerable after later edits.

## Consequences

New settings are a `Rules` impl, not a table. Kits, guardrails, and skills keep
their own tables until someone moves them; environments keep theirs because a
snapshot spans variables and secrets, but share the response types of the
history panel.
