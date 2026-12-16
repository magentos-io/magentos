# Agents ask for what they lack

An agent that needs a capability it does not hold, such as the network for a
package install, asks a person. The person approves, narrows, or denies, and an
approval is an ordinary grant that ends.

```text
agent: capability_request(capability, limits, reason, task)
  → a pending request, recorded with the task and the reason
person: sees it in the web console, the terminal UI, or the CLI
  → approve | narrow | deny
  → an approval creates an expiring grant for that agent at that scope
agent: its next command checks again and uses the grant
```

## Switching it on

Requests are off until a scope turns them on. The widest scope that sets it
decides, and a narrower scope can only turn it off:

```bash
magentos access delegation on --organization <id>
magentos access delegation off --project <id>     # this project opts out
magentos access delegation show --project <id>
```

With it off the request route refuses, and a grant made from an earlier
request stops working only when it expires or is revoked.

## What an agent may ask for

Only a capability that is `requestable`, never one above the agent ceiling
(see [CAPABILITIES.md](CAPABILITIES.md)), and only for its own project or one
of its repositories. A request names every limit the capability declares, so
`io.magentos.exec.network` always comes with the hosts. At most five requests
wait per agent, and one that nobody answers in 24 hours expires.

The agent's reason is shown to the person as text. Nothing reads it as an
instruction.

## Answering

```bash
magentos access requests list --status pending
magentos access requests approve <id> --ttl 30m
magentos access requests narrow <id> --limit hosts=pypi.org --ttl 15m
magentos access requests deny <id>
```

The terminal UI takes `answer <id> approve|deny`, and the web console's
**Kits and access** section has a Requests tab. Whoever answers needs
`io.magentos.access.manage` at the request's scope and holds the capability
they approve, with limits at least as wide: an approval never gives more than
the approver has.

An agent with an MCP connection asks with the `capability_request` tool, and
one with the CLI with `magentos access request`.
