# Capabilities are declared by modules, and grants never widen

`GET /v1/me` used to build its answer from one table with three columns, one
per kind of caller. Adding exec, kits, and tools, and letting a user or an
agent hold something its kind does not, needed more than a table.

## Decision

Each module declares its capabilities as data (`CapabilityDescriptor`), and one
pure function, `magentos_domain::access::Access::decide`, answers "may this
caller do this here?". Grants add to what a kind has by default, at a scope,
with limits and an expiry, and three rules hold wherever a grant is made:

- a grant never gives more than its granter holds (the same capability, limits
  at least as narrow, a scope inside the granter's);
- a capability above the agent ceiling is never granted to an agent;
- a grant to an agent ends.

An agent that lacks a capability may ask a person (`access_requests`); an
approval is an ordinary grant.

## Why

The runner, the API's route guards, the CLI, the terminal UI, and the console
all need the answer, and a rule written five times is five rules. A module that
is off registers nothing, so its routes and screens go with it.

## Alternatives rejected

- **A role table**: roles are bundles of capabilities, which this has
  (`Role`), but a role alone cannot carry limits such as the hosts of a network
  grant.
- **Letting agents hold management capabilities with a short expiry**: the
  runner is untrusted, and a short grant of `*.manage` is still `*.manage`.

## Consequences

`GET /v1/me` lists more capabilities than before; the old ones are listed as
they were. Every new mutation route checks the same function.
