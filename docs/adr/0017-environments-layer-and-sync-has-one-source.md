# Environments layer like GitHub's, and each sync link has one source

Scoped secrets reach a task by organisation, user, and project only, with no
names for "test" or "staging", no plain variables, no repository scope, and no
link to the platforms where the same values already live.

## Decision

An **environment** is a named set of variables and secrets defined at an
organisation, user, project, or repository. Values without an environment form
the **base layer** of their scope. A task receives, last wins: owner base,
project base, repository base, owner environment, project environment,
repository environment. The environment beats the base and the narrower scope
beats the wider one, as in GitHub. One pure function in `magentos-domain`
decides it.

A **sync link** binds one scope and environment to one external target with one
**direction**: `push` (Magentos is the source) or `pull` (the target is). Never
both on one link.

## Why

GitHub's precedence is what operators already know. A link with one source
cannot loop or fight over a value, and GitHub never returns a secret's value,
so a two-way merge with it is impossible for secrets anyway.

## Alternatives rejected

- **Variables only, no named environments**: cannot say that `test` and
  `staging` differ.
- **Two-way sync with conflict resolution**: needs values from both sides, and
  asks operators to settle conflicts over values they cannot see.

## Consequences

An agent may use an environment only when its agent access allows it, so a
mirrored `production` never reaches a runner. Every write makes a revision.
