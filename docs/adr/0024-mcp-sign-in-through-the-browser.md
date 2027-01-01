---
status: proposed
---

# MCP clients sign in through the browser, as an agent their user owns

The Streamable HTTP MCP server takes only `Bearer mag_...`. We add the OAuth 2.1 flow the MCP authorization specification asks of a remote server, so that Claude Code, Cursor, and Codex can open a web page, sign the person in, and hold a token, with no static secret. `mag_` keys keep working unchanged.

The tools (`task_claim`, `task_renew`, `change_propose`) are agent calls: the API lets only an agent principal hold a lease (`agent_may_call`). So the sign-in does not give the client the person's own token. At consent the person picks one of **their agents** (an agent they own), and the identity service mints an access token for that agent: `kind=agent`, `sub` the agent, `project` its project, plus `act` naming the person who delegated it. The MCP server and the API see the agent principal they already know and need no new rule.

## Considered options

- **Give the client the user's token.** Rejected: a user cannot claim or renew, so every lease tool would fail, and widening `agent_may_call` to users blurs who holds a lease.
- **Pre-registered clients only.** Rejected: MCP clients register themselves (RFC 7591) and have no place to paste a `client_id`.
- **A separate OAuth server in front of MCP.** Rejected: identity already holds sessions, PKCE, providers, and keys. A second issuer would need its own JWKS and its own revocation.

## Consequences

- The identity service becomes an OAuth authorization server for public clients. It must rate-limit and cap dynamic registration, which is open to the internet.
- Revoking the agent, disabling the person, or ending the session ends the client's access within one token lifetime.
- The consent page is the only place a person delegates an agent to a client. An unknown client is never approved by a link alone.
