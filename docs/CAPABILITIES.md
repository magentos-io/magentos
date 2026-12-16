# Capabilities and grants

A **capability** is one thing a caller may do, named in the `io.magentos`
namespace (`io.magentos.change.review`, `io.magentos.exec.network`). Every
module declares its own capabilities in `magentos_contracts::access`
(`BUILT_IN_CAPABILITIES`), and one function answers every "may this caller do
this here?": `magentos_domain::access::Access::decide`. The API's route
guards, `GET /v1/me`, the runner before each command, and the answers the CLI,
the terminal UI, and the web console show all call it, so they cannot
disagree.

## What a capability says

| Field | Meaning |
| --- | --- |
| `defaults` | who has it with no grant: the operator and administrators, agents, members |
| `scopes` | where a grant of it may apply: `deployment`, `organization`, `project`, `repository` |
| `risk` | `high` capabilities reach the network, run arbitrary code, or change who may do what |
| `agent_grantable` | whether an agent may ever hold it; one that is not is above every agent's ceiling |
| `requestable` | whether an agent may ask a person for it |
| `max_ttl_seconds` | the longest a grant to an agent lasts |
| `params` | the limits a grant may carry, such as `hosts` |
| `module` | a capability of a module that is off is never allowed |

`GET /v1/access/capabilities` lists them, and `magentos access capabilities`
prints the list.

## Grants

A grant gives one user or agent a capability at a scope, with limits and an
expiry. It applies at that scope and everywhere below it.

```bash
magentos access grant io.magentos.exec.network --agent <id> --project <id> \
  --limit hosts=pypi.org,files.pythonhosted.org --ttl 1h
magentos access grants --agent <id>
magentos access revoke <grant id>
magentos access can io.magentos.exec.network --agent <id> --project <id> --limit hosts=pypi.org
```

`access can` answers with the decision and what decided it: the default of the
caller's kind, a grant, the agent ceiling, a scope that does not apply, a
module that is off, or limits wider than the grant's.

A grant takes effect on the next call and a revoke too: nothing waits for a
token to expire, and a running attempt that asks again is refused.

## The rules that always hold

- **No escalation.** Granting needs `io.magentos.access.manage` at the scope
  and the capability itself, held at least as widely: the same limits or
  narrower, at a scope inside the granter's. A user who may reach only
  `pypi.org` cannot grant `crates.io`.
- **The agent ceiling.** `io.magentos.shell.use`, `secret.manage`,
  every `*.manage`, `kit.image.raw`, and the rest that declare
  `agent_grantable = false` are never granted to an agent, whatever an
  administrator tries. An agent never grants or answers anything.
- **A grant to an agent ends.** It names every limit of the capability and
  lasts at most `max_ttl_seconds`.
- **Everything is attributed.** Grants and revokes are written to the change
  log by the trigger of `access_grants`, and the events
  `io.magentos.access.grant_created.v1`, `grant_revoked.v1`,
  `request_created.v1`, `request_answered.v1`, and `delegation_changed.v1`
  carry who acted.

## Roles

A role is a named bundle of capabilities, granted together:
`reviewer`, `kit-author`, and `exec-operator`
(`magentos access roles`, `magentos access grant --role kit-author ...`).
A role stores nothing of its own: it expands to ordinary grants.

## Agents ask, people answer

See [DELEGATION.md](DELEGATION.md).
