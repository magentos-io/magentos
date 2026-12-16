# Agents review and test changes, and their verdicts count

A change used to need the Git host's checks and an operator's approval.
Magentos now also asks its own agents to **test** a change and to **review**
it, and a quorum of approving reviews, agents and operators together, lets it
be validated. Operators may ask for none, so agents alone can merge.

Verification tasks are tasks: they are claimed, leased, placed, and watched
like any other, and end with a result instead of a proposal. The rules live in
`magentos_domain::verification`: `plan` says which tasks a change needs and
`judge` says what the answers amount to.

## Why a verdict may decide

ADR 0004 lets decisions use only observed facts, and a runner is untrusted.
What the control plane observes is that a review or test was submitted under a
live lease, for a commit. That it was not written by the change's author, not
repeated by one reviewer, and made for the current commit is checked by
`judge`. A test that asks for a container is refused when it ran in a
worktree. Tests are also read against the Git host's checks when the
repository has them. A scope can tighten all of this, never relax it.

## Alternatives rejected

- **Agent verdicts advisory only**: safe, but it leaves the cost of review on
  operators, which is what this removes.
- **Server-run executors**: a new service to hold repository secrets, while a
  runner host already owns containers and capacity (ADR 0005).
