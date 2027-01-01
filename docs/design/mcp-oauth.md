# MCP sign-in through the browser: technical diagrams

Status: implemented, see [ADR 0024](../adr/0024-mcp-sign-in-through-the-browser.md).
The diagrams are Mermaid, which GitHub renders.

## 1. Modules and seams

```mermaid
flowchart LR
    subgraph Client["MCP client (Claude Code, Cursor, Codex)"]
        C[OAuth 2.1 public client + PKCE]
    end
    subgraph MCP["magentos-mcp"]
        CR["credential (new)<br/>mag_ key or agent JWT"]
        WK["/.well-known/oauth-protected-resource"]
        T["tools: task_claim, task_renew, change_propose ..."]
    end
    subgraph ID["magentos-identity"]
        OA["oauth (new)<br/>register / authorize / consent"]
        TK["token<br/>authorization_code, refresh_token"]
        LG["login + providers (existing)"]
        KS["keys: Ed25519 + JWKS"]
        DB[("magentos_identity<br/>oauth_clients, oauth_authorizations,<br/>known_agents + owner_id")]
    end
    AT["magentos-auth-token<br/>verifier + act claim"]
    API["magentos-api (unchanged)"]
    NATS{{"NATS: io.magentos.agent.*"}}
    CP[("control plane DB")]

    C -->|1 MCP call, no token| CR
    CR -.->|401 + resource_metadata| C
    C --> WK
    C -->|register, authorize, token| OA
    OA --> LG
    OA --> TK
    TK --> KS
    OA --- DB
    C -->|Bearer| CR
    CR --> AT
    AT -.->|cached JWKS| KS
    CR --> T --> API --> CP
    CP -->|agent created/updated/disabled, owner_id| NATS --> DB
```

## 2. Sign-in, end to end

```mermaid
sequenceDiagram
    autonumber
    actor P as Person
    participant C as MCP client
    participant M as mcp
    participant I as identity
    participant IdP as Identity provider
    participant A as api

    C->>M: POST /mcp (no token)
    M-->>C: 401, WWW-Authenticate: resource_metadata=...
    C->>M: GET /.well-known/oauth-protected-resource
    M-->>C: resource, authorization_servers=[identity]
    C->>I: GET /.well-known/oauth-authorization-server
    I-->>C: endpoints, S256 only
    C->>I: POST /v1/oauth/register (redirect_uris)
    I-->>C: client_id (mcl_...)
    C->>P: open browser
    P->>I: GET /v1/oauth/authorize (client_id, redirect_uri, code_challenge, state, resource)
    I->>IdP: existing OIDC sign-in (state, nonce, PKCE)
    IdP-->>I: callback, ID token verified
    I-->>P: consent page (client name, pick one of your agents)
    P->>I: POST approve (form, single-use nonce)
    I-->>C: 302 redirect_uri?code=mic_...&state
    C->>I: POST /v1/token (code, code_verifier, client_id)
    I-->>C: agent access token (act = person), session token
    C->>M: POST /mcp, Authorization: Bearer JWT
    M->>M: verify signature, iss, aud, exp, kind=agent
    M->>A: tool call under the same token
    A-->>M: result
    M-->>C: tool result
    Note over C,I: every 5 min: refresh_token grant, rotated, agent and person re-checked
```

## 3. Life of a grant

```mermaid
stateDiagram-v2
    [*] --> Pending: /authorize stored (10 min)
    Pending --> SignedIn: provider callback ok
    Pending --> Expired: timeout
    SignedIn --> Approved: form POST with agent chosen
    SignedIn --> Denied: person refuses
    Approved --> Active: code redeemed with valid verifier (1 min)
    Approved --> Expired: code unused
    Approved --> Revoked: wrong verifier spends the code
    Active --> Active: refresh rotates the session token
    Active --> Revoked: replayed code or replaced session token
    Active --> Revoked: agent disabled or deleted
    Active --> Revoked: person disabled
    Active --> Revoked: logout, idle or max lifetime
    Expired --> [*]
    Denied --> [*]
    Revoked --> [*]
```

## 4. Data model (identity database)

```mermaid
erDiagram
    accounts ||--o{ oauth_authorizations : "user_id"
    known_agents ||--o{ oauth_authorizations : "agent_id"
    oauth_clients ||--o{ oauth_authorizations : "client_id"
    oauth_authorizations ||--o| sessions : "becomes"
    accounts ||--o{ known_agents : "owner_id (new)"

    oauth_clients {
        text client_id PK "mcl_..."
        text client_name
        text[] redirect_uris
        timestamptz created_at
        timestamptz last_used_at
        timestamptz expires_at
    }
    oauth_authorizations {
        uuid id PK
        text client_id FK
        text redirect_uri
        text code_challenge
        text state_hash
        text resource
        uuid user_id FK
        uuid agent_id FK
        text code_hash "mic_, 1 min, single use"
        timestamptz expires_at
        timestamptz approved_at
        timestamptz redeemed_at
    }
    known_agents {
        uuid agent_id PK
        uuid project_id
        uuid owner_id "new, nullable"
        timestamptz disabled_at
        timestamptz deleted_at
    }
```

## 5. What the token says

```mermaid
flowchart TB
    subgraph Today["mag_ key, exchanged by the API"]
        T1["kind=agent, sub=agent, project, sid=key"]
    end
    subgraph New["browser sign-in"]
        T2["kind=agent, sub=agent, project,<br/>sid=grant, act.sub=person (new)"]
    end
    T1 --> P["Principal::Agent"]
    T2 --> P
    P --> R["agent_may_call allowlist: claim, renew, release, reports ..."]
    T2 -.->|audit| L["change log: agent X, delegated by person Y"]
```

## 6. Routing in the k3s deployment

```mermaid
flowchart LR
    U["Internet"] --> TR["Traefik (TLS)"]
    TR -->|mcp host: /mcp, /.well-known/oauth-protected-resource, /healthz| M["mcp :8090"]
    TR -->|api host: /identity/* incl. /.well-known/oauth-authorization-server| API["api :8080"]
    API -->|forwards /identity/*| I["identity :8085"]
    M -->|JWKS fetch, cached| I
    M -->|tool calls| API
```

## 7. Decision at the MCP edge

```mermaid
flowchart TD
    S["Authorization header"] --> A{"present, scheme Bearer?"}
    A -- no --> X1["401 + resource_metadata"]
    A -- yes --> B{"starts with mag_?"}
    B -- yes --> K["AgentKey: forward to the API (unchanged)"]
    B -- no --> J{"three-part JWT?"}
    J -- no --> X2["401 invalid_token"]
    J -- yes --> V{"signature, iss, aud, exp ok?"}
    V -- no --> X3["401 invalid_token, client refreshes"]
    V -- yes --> D{"kind = agent?"}
    D -- no --> X4["401: user and operator tokens refused"]
    D -- yes --> F["Jwt: forward to the API"]
```

## 8. Current implementation against the proposal

### Current authentication path

```mermaid
sequenceDiagram
    autonumber
    participant C as MCP client
    participant M as mcp (Streamable HTTP)
    participant A as api (authenticate middleware)
    participant X as auth-token Authenticator
    participant I as identity

    C->>M: POST /mcp, Bearer mag_...
    M->>M: shape check only: mag_ prefix, length, ASCII
    M->>A: tool call, same token
    A->>X: authenticate(bearer)
    alt JWT (verifies against cached JWKS)
        X-->>A: AccessClaims
    else other credential (mag_ key, operator token)
        X->>I: POST /v1/token (RFC 8693 exchange), cached until shortly before exp
        I-->>X: agent access token
        X-->>A: AccessClaims
    end
    A->>A: principal(claims), agent_may_call allowlist
    A-->>M: result, or 401 as a tool error
```

### Proposed path

```mermaid
sequenceDiagram
    autonumber
    participant C as MCP client
    participant M as mcp
    participant A as api
    participant I as identity

    C->>M: POST /mcp, Bearer JWT (from browser sign-in)
    M->>M: verify JWT locally (new): signature, iss, aud, exp, kind=agent
    alt invalid or expired
        M-->>C: HTTP 401 + WWW-Authenticate resource_metadata, client refreshes
    else valid
        M->>A: tool call, same JWT
        A->>A: Authenticator verifies it (already supported), principal = Agent
        A-->>M: result
    end
    Note over C,I: mag_ keys still take the current path
```

### What stays, what changes

| Area | Today | Proposed | Change |
|---|---|---|---|
| MCP accepted credentials | `mag_` only; anything else `401 NotAnAgentToken` | `mag_` or an agent JWT | `mcp/credential` (new) |
| MCP token check | shape only; the API decides, and an invalid token is a tool error | JWTs verified locally so an expired one is an HTTP `401` with a challenge | new; `mag_` unchanged |
| `WWW-Authenticate` | bare `Bearer` | `Bearer resource_metadata=...` | small |
| OAuth discovery | none | protected-resource document on MCP, authorization-server document on identity | new |
| Client registration | none | RFC 7591 dynamic registration, public clients | new table and route |
| Browser sign-in | CLI only (`login`, loopback redirect, PKCE) | any registered client via `/oauth/authorize` | new route, reuses `login` |
| Consent | none (device page approves a device) | page where the person picks one of their agents | new, modelled on `device.rs` |
| Token for the client | `mag_` exchanged by the API | agent JWT minted by identity | `token.rs` gains a grant |
| Token claims | no delegation | `act` (the person) | `auth-token` claim |
| API authentication | `Authenticator` verifies JWTs or exchanges credentials | same | none |
| API authorization | `agent_may_call` for agents | same, as the principal is an agent | none |
| Agent ownership in identity | not stored | `known_agents.owner_id` from events | migration and `events.rs` |
| Revocation | revoke the key; effective within one token lifetime | also disable the agent or person, or end the grant | reuses `known_agents` |
| Audit | actor is the agent | actor is the agent, with `act` in the operation | small |
| Secret at rest on the client | `mag_` in a header or environment variable | none: a short-lived JWT and a rotating session token | the goal |

### Two consequences of reading the current code

1. **The API needs no change.** `Authenticator::authenticate` already verifies a JWT directly and exchanges anything else, so an agent JWT from the new flow passes the existing middleware and `agent_may_call`. All the work is in identity and in the MCP edge.
2. **Local verification in MCP is still worth it.** The MCP server could forward any JWT and let the API judge it, as it does for `mag_`. But then an expired token would come back as a tool error, and OAuth clients only refresh when they see an HTTP `401` with `WWW-Authenticate`. So the edge must verify, even though the API verifies again.

### Risks that the current code does not cover

- `known_agents.owner_id` is missing, and events already consumed have no backfill, so the consent page needs a one-time reconciliation.
- `AccessClaims.aud` is a single string, so a second audience would touch every verifier. The proposal keeps `io.magentos` and records `resource` on the grant.
- The CLI's `login` flow has no `client_id`, so it keeps working as is. The new flow must not widen its redirect allowlist.

## 9. One sign-in pipeline, with consent as a later stage

OAuth does not get its own login. `GET /v1/oauth/authorize` only records the
request and starts the existing sign-in with a new `login::Target::OAuth(id)`,
next to `Client` and `Device`. The provider callback stays the only place an
account is found, linked, invited, or created, so registration and login rules
(invitation claim, `provisioning = "jit"`, bootstrap admins, refusal of a
provider that would take over an active account) apply unchanged. Only what
happens *after* the account is resolved differs by target:

| Target | After the account is resolved |
|---|---|
| `Client` | redirect to the client with a one-time code |
| `Device` | approve the device authorization |
| `OAuth` (new) | go on to onboarding, then consent, then redirect with a code |

```mermaid
flowchart TD
    A["GET /v1/oauth/authorize<br/>client_id, redirect_uri, PKCE, state, resource"] --> R["record oauth_authorization (pending)"]
    R --> S["login::send_to_provider(Target::OAuth)"]
    S --> P["SSO provider"]
    P --> CB["GET /v1/oidc/callback (existing)<br/>verify ID token, state, nonce"]
    CB --> AC{"account resolution (existing)"}
    AC -- "invitation claimed, JIT, or bootstrap admin" --> OK["account active"]
    AC -- "known identity" --> OK
    AC -- "refused: no invitation, or would take over an active account" --> E1["error page, authorization ends (no redirect with a code)"]
    OK --> ON{"onboarding complete?<br/>owns at least one active agent"}
    ON -- no --> O1["onboarding page: register an agent in the console,<br/>then resume (authorization kept 30 min)"]
    O1 --> ON
    ON -- yes --> CO["consent page: client name, redirect host,<br/>pick one of your agents"]
    CO -- approve --> CODE["mic_ code bound to client, PKCE, user, agent"]
    CO -- deny --> E2["redirect with error=access_denied"]
    CODE --> RD["302 to redirect_uri?code&state"]
    RD --> T["POST /v1/token -> agent JWT + session token"]
```

```mermaid
stateDiagram-v2
    [*] --> Pending: /authorize recorded
    Pending --> SigningIn: sent to provider
    SigningIn --> Refused: account resolution refuses
    SigningIn --> Onboarding: account active, no usable agent
    SigningIn --> Consent: account active, has an agent
    Onboarding --> Consent: agent registered, resumed
    Onboarding --> Expired: not finished in time
    Consent --> Approved: form POST
    Consent --> Denied: person refuses
    Approved --> Active: code redeemed
    Refused --> [*]
    Denied --> [*]
    Expired --> [*]
    Active --> [*]
```

### Consequences for the earlier steps

- **Step 2 changes.** The authorization row gains the stages above
  (`Pending`, `SigningIn`, `Onboarding`, `Consent`, `Approved`) and its
  lifetime grows from 10 to 30 minutes, because onboarding happens in another
  page. The consent page does not start a sign-in: it requires the account the
  callback resolved, kept on the row, never in a cookie the client could set.
- **Onboarding is not built in identity.** Agents belong to the control plane,
  so identity cannot create one. The onboarding page sends the person to the
  console (the setup flow that exists there) with a return link, and the
  consent page reads `known_agents.owner_id` again when they come back. The
  link carries only the authorization id; the row decides what resumes.
- **A refused account never reaches consent.** Refusal, a disabled account, or
  an expired invitation end the authorization without a code, the same pages
  the CLI sign-in shows today.
- **Tests gain the pipeline cases:** a first sign-in that claims an invitation
  then consents; a JIT sign-in; a refused email; an account with no agent that
  onboards and resumes; a resume after expiry; a resume by someone else's
  session.

## 10. As built, where it differs from the plan

- **Agent names.** `known_agents` keeps the agent's `name` as well as its
  `owner_id`, so the consent screen can show agents by name. Both come from the
  agent events; `magentos-identity import` fills them for agents that existed
  before.
- **One settings name.** The MCP server reads the API's own
  `MAGENTOS_IDENTITY_ISSUER` (the issuer URL, ending in `/identity`) and
  `MAGENTOS_IDENTITY_URL`, plus its own `MAGENTOS_MCP_PUBLIC_URL`. Sign-in turns
  on only when both the issuer and the public URL are set.
- **The attempt constraint.** `login_attempts` answers exactly one of a client,
  a device, or an authorization request; migration `0008` widens that check.
- **Replay.** Sessions record the authorization that opened them
  (`oauth_authorization_id`), so a code that comes back after it was spent
  revokes them.
- **Discovery.** The API forwards `/.well-known/oauth-authorization-server/identity`
  and `/.well-known/openid-configuration/identity` to the identity service,
  for clients that look under an issuer with a path.
- **`resource`.** It is recorded on the authorization and validated as a URL,
  but tokens keep the audience `io.magentos`.
- **Scope.** The delegated token carries `scopes = ["io.magentos.mcp"]`. The MCP
  server requires it, and the API narrows such a token to the routes the eleven
  tools call (`mcp_may_call`, a subset of `agent_may_call`). `resource` is
  checked against `MAGENTOS_OAUTH_RESOURCES` when that is set. The Git proxy
  is not narrowed: the agent pushes the task's branch with this token.
- **Connected sessions.** `GET`/`DELETE /identity/v1/oauth/sessions` list and
  end a person's own; the account page's *Connected apps* card uses them.
  Refreshing a session keeps its client from expiring as unused.
- **Not built.** Per-IP rate limiting of registration (it is bounded globally),
  an administrator's view of everyone's connected sessions, a CLI command for
  them, and the `act` claim in the change log's operation text (`sid` and `sub`
  already identify the agent).
