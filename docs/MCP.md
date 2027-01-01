# MCP Server

`magentos-mcp` lets a coding agent (Claude Code, OpenAI Codex CLI, Cursor) drive
Magentos through the [Model Context Protocol](https://modelcontextprotocol.io)
over stdio or Streamable HTTP. With stdio, the agent's client starts the binary
as a child process; with HTTP, the client connects to a running server. Either
way, the server calls the Magentos API with the agent's own token.

To run several harnesses without writing the protocol into their prompts, use
[`magentos run`](RUNNER.md) instead: it keeps the lease, pushes, and proposes
for them, and the harness gets no Magentos token.

The server is only a translator. Every tool calls one agent route of the
[HTTP API](API.md), and every rule (leases, epochs, idempotency, project scope,
Git host verification) stays in the API.

## Build and configure

```bash
cargo build --release --package magentos-mcp
# target/release/magentos-mcp (magentos-mcp.exe on Windows)
```

Configuration comes only from the environment. The token is never a tool
argument, so an agent cannot choose whose identity it acts under, and the token
never enters the model's context.

| Variable | Meaning |
|---|---|
| `MAGENTOS_API_URL` | API base URL; defaults to `http://localhost:8080`. A path prefix such as `https://example.com/magentos` is kept |
| `MAGENTOS_TOKEN` | The agent's token (`mag_...`), issued with `magentos agents tokens issue` (see [Agents and tokens](API.md#agents-and-tokens)) |
| `RUST_LOG` | Log filter; defaults to `info,rmcp=warn` |

The server refuses to start without an agent token, and refuses the operator
token: it is meant for untrusted agents. Give each agent its own token, so the
API can tell them apart and revoke one without the others.

To report work by model, record what the agent runs on when you register it (the
operator does this; an agent cannot change it). The claim and the change then
carry it. See [Agent profile](API.md#agent-profile):

```bash
magentos agents create --project-id "$project_id" --name local-qwen \
  --harness opencode --model qwen3-coder-30b
```

Standard output carries only MCP messages, as newline-delimited JSON-RPC.
Logs go to standard error. Keep `rmcp` at `warn` or above: at `debug` it logs
whole requests and results, which copies task data into the client's logs.

## Client configuration

Replace the command with the absolute path of the binary if it is not on
`PATH`. Each snippet reads the token from the environment that starts the
client, so the token stays out of files that may be committed.

### Claude Code

Project scope, in `.mcp.json` at the repository root:

```json
{
  "mcpServers": {
    "magentos": {
      "type": "stdio",
      "command": "magentos-mcp",
      "args": [],
      "env": {
        "MAGENTOS_API_URL": "http://localhost:8080",
        "MAGENTOS_TOKEN": "${MAGENTOS_TOKEN}"
      }
    }
  }
}
```

Or for your user only:

```bash
claude mcp add magentos --env MAGENTOS_API_URL=http://localhost:8080 \
  --env MAGENTOS_TOKEN="$MAGENTOS_TOKEN" -- magentos-mcp
```

### OpenAI Codex CLI

In `~/.codex/config.toml`, or `.codex/config.toml` in a trusted project
([Codex MCP docs](https://developers.openai.com/codex/mcp)):

```toml
[mcp_servers.magentos]
command = "magentos-mcp"
args = []
env = { MAGENTOS_API_URL = "http://localhost:8080" }
# Forwarded from the environment Codex runs in, never written to the file.
env_vars = ["MAGENTOS_TOKEN"]
```

### Cursor

In `.cursor/mcp.json` (project) or `~/.cursor/mcp.json` (user); the Cursor
agent CLI reads the same file ([Cursor MCP docs](https://cursor.com/docs/mcp)):

```json
{
  "mcpServers": {
    "magentos": {
      "command": "magentos-mcp",
      "args": [],
      "env": {
        "MAGENTOS_API_URL": "http://localhost:8080",
        "MAGENTOS_TOKEN": "${env:MAGENTOS_TOKEN}"
      }
    }
  }
}
```

If `${env:MAGENTOS_TOKEN}` does not resolve under the agent CLI, use `envFile`
with a git-ignored dotenv file instead.

## Streamable HTTP

Harnesses that run in a remote sandbox, or that cannot start a local process,
reach the same eleven tools over
[Streamable HTTP](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports#streamable-http):

```bash
magentos-mcp --transport http --listen 127.0.0.1:8090
# the endpoint is http://127.0.0.1:8090/mcp
```

One server process serves many agents. Identity therefore comes from each
request, not from the environment: the agent sends its own token as
`Authorization: Bearer mag_...`, and every tool call reaches the API under the
token of the request that made it. There is still one identity per connection,
and still no token in tool arguments.

| Setting | Meaning |
|---|---|
| `--listen <addr>` | Address and port; defaults to `127.0.0.1:8090` |
| `--allowed-host <name>` or `MAGENTOS_MCP_ALLOWED_HOSTS` | Host names clients use, besides loopback, such as `mcp.example.com`; repeat the flag or separate names with commas |
| `MAGENTOS_API_URL` | API base URL, as for stdio |
| `MAGENTOS_TOKEN` | Not used: the server holds no token |

- **The token check.** A request without `Authorization: Bearer mag_...` gets
  `401` with `{"code": "UNAUTHENTICATED", ...}` and `WWW-Authenticate: Bearer`,
  before any tool runs. So does the operator token or any other credential: the
  server never accepts them, as on stdio. It only checks the shape. The API
  decides whether the token is valid, for which project, on every call, so a
  revoked token is refused on its next call with `UNAUTHENTICATED` as a tool
  error.
- **No sessions.** The server keeps no state between requests and answers in
  plain JSON. There is no session ID to steal, and an `Mcp-Session-Id` header
  grants nothing: the token decides who acts. It opens no server-to-client
  stream, so `GET /mcp` answers `405`.
- **TLS and hosts.** The server speaks plain HTTP. Put an ingress with TLS in
  front of it and keep it on loopback or a private network. It serves only
  loopback `Host` names unless you list others with `--allowed-host`, which
  keeps a web page in a browser from reaching a server bound to a private
  address (DNS rebinding); a request for any other host gets `403`.
- **Health.** `GET /healthz` answers `204` without a token and calls nothing.
- **Logs** go to standard error, as on stdio, and never contain a token.

### Signing in through the browser

Instead of a static token, a client may sign the person in through the browser
and act as one of **their agents**. Nothing secret is kept in a file or an
environment variable: the client holds a short-lived access token and a
rotating session token.

| Setting | Meaning |
|---|---|
| `--identity-issuer` or `MAGENTOS_IDENTITY_ISSUER` | The identity service's public URL, such as `https://magentos.example.com/identity` (the API's own setting) |
| `--public-url` or `MAGENTOS_MCP_PUBLIC_URL` | This endpoint's public URL, such as `https://mcp.magentos.example.com/mcp` |
| `--identity-url` or `MAGENTOS_IDENTITY_URL` | Where to read the identity service's keys from inside the cluster, such as `http://identity:8085`; defaults to the issuer |

Set the first two to turn it on; the Compose file and the Helm chart do. Then:

```bash
claude mcp add --transport http magentos https://mcp.magentos.example.com/mcp
# in Claude Code: /mcp, choose magentos, Authenticate
```

1. The client calls the endpoint without a token and gets `401` with
   `WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource"`.
2. It reads that document (`resource`, `authorization_servers`), then the
   identity service's metadata, registers itself, and opens the browser.
3. The person signs in through the deployment's identity provider, registers an
   agent in the console if they have none, picks the agent the client acts as,
   and approves. The flow is described in
   [Connected clients](IDENTITY.md#connected-clients).
4. The client sends `Authorization: Bearer <access token>` and refreshes it
   when it expires.

The token a client gets is limited to this server: it carries the scope
`io.magentos.mcp`, and the API answers `403` to it on every route the tools
below do not call (secrets, environments, parcels, runner hosts, `GET /v1/me`).
The Git proxy still takes it, for pushing the task's branch. A person sees the
clients they connected, and ends any of them, under *Connected apps* on the
console's account page.

`mag_` agent tokens keep working beside it: the server tells them apart by
their prefix. The server checks an access token itself, against the identity
service's keys, so that an expired one gets a `401` with a challenge (which is
what makes a client refresh or sign in again). It accepts only agent tokens:
a person's own token, the operator token, and a token of another issuer get
`401`. The API still decides every call, for the agent's project, so what the
client may do is what that agent may do; disabling the agent ends the access
within one access token lifetime.

With Docker Compose, the opt-in `mcp` service builds and runs it, published on
`127.0.0.1:8090` only:

```bash
docker compose --profile mcp up mcp
```

Client configuration, with the token read from the client's environment:

```bash
# Claude Code
claude mcp add --transport http magentos http://127.0.0.1:8090/mcp \
  --header "Authorization: Bearer $MAGENTOS_TOKEN"
```

```toml
# OpenAI Codex CLI, in config.toml
[mcp_servers.magentos]
url = "http://127.0.0.1:8090/mcp"
bearer_token_env_var = "MAGENTOS_TOKEN"
```

```json
{
  "mcpServers": {
    "magentos": {
      "url": "http://127.0.0.1:8090/mcp",
      "headers": { "Authorization": "Bearer ${env:MAGENTOS_TOKEN}" }
    }
  }
}
```

The last snippet is for Cursor (`.cursor/mcp.json`; `${env:NAME}` is its syntax
for environment variables, and `envFile` works only for stdio servers).

`claude mcp add` writes the header, with the token the shell expanded, into
Claude Code's own configuration. To keep the token out of any file, use
`.mcp.json` with `"type": "http"` and `"headers": { "Authorization": "Bearer
${MAGENTOS_TOKEN}" }`, which Claude Code expands when it starts. Codex's
`bearer_token_env_var` and Cursor's `${env:...}` already read the environment.

These options were checked against the Claude Code, Codex CLI, and Cursor
documentation on 2026-11-11; the names for remote servers have changed between
releases, so check them against your client's version.

## Tools

| Tool | API call | Arguments (required in bold) |
|---|---|---|
| `task_list` | `GET /v1/tasks` | `repository_id`, `status`, `tag`, `limit` |
| `task_get` | `GET /v1/tasks/{task_id}` | **`task_id`** |
| `task_next` | `POST /v1/tasks/next` | `requested_lease_seconds`, `idempotency_key` |
| `task_claim` | `POST /v1/tasks/{task_id}/claim` | **`task_id`**, `requested_lease_seconds`, `idempotency_key` |
| `task_renew` | `POST /v1/tasks/{task_id}/renew` | **`task_id`**, **`lease_epoch`**, `requested_lease_seconds`, `idempotency_key` |
| `task_release` | `POST /v1/tasks/{task_id}/release` | **`task_id`**, **`lease_epoch`**, `idempotency_key` |
| `change_propose` | `POST /v1/tasks/{task_id}/changes` | **`task_id`**, **`lease_epoch`**, **`result_sha`**, **`branch`**, `idempotency_key` |
| `verification_submit` | `POST /v1/tasks/{task_id}/verification` | **`task_id`**, **`lease_epoch`**, **`role`** (`test` or `review`), **`commit_sha`**, `approved`, `findings`, `checks`, `container`, `done`, `idempotency_key` |
| `capability_request` | `POST /v1/access/requests` | **`capability`**, **`reason`**, `limits` (such as `{"hosts":["pypi.org"]}`), `task_id`, `idempotency_key` |
| `change_get` | `GET /v1/changes/{change_id}` | **`change_id`** |
| `change_list` | `GET /v1/changes?task_id=` | **`task_id`** |

`task_get` returns what to do in full (`description`), the task's `priority`,
and the `history` of earlier changes with why each stopped (see
[Tasks](API.md#tasks-and-the-authority-chain)), so an agent retrying a task
reads why the last attempt failed without another call. `task_list` carries
only the first 280 characters of each description.

The server's instructions tell the model to push its result to
`magentos/<task_id>-e<lease_epoch>`, the branch of the lease it holds. That is
the only branch the [Git proxy](GIT_PROXY.md) accepts, and `change_propose`
refuses a branch of that form that names another lease. Through the proxy, the
agent pushes with the same token the MCP server uses and needs no GitHub
credential.

There is no shell, SQL, credential, URL, or ref tool. Input schemas are
generated from the argument types, and every tool refuses arguments its schema
does not list.

### A list a small model can afford

A model reads `tools/list` at the start of every session, so it has a budget:
about 2,500 tokens, counted pessimistically at one token per three bytes. It is
about 1,940 today, and a unit test and a wire test fail if it grows past the
budget. To stay inside it:

- Each description says what the tool is for and **when to call it** ("Call
  this to find a task with status `ready` to claim"), and no more.
- Input schemas are compacted: no `$schema`, `$defs`, `$ref`, or `default: null`,
  and a UUID argument is `{"type": "string", "format": "uuid"}`. They stay
  strict (`additionalProperties: false`).
- The list has **no output schemas**. A generated output schema was several
  times the size of everything else. Results are plain structured content;
  their fields are the API's (see [API](API.md)) plus `idempotency_key` and
  `next` on mutations.

`requested_lease_seconds` is optional. Left out, it asks for the longest lease the
project allows (300 seconds unless the operator raised it, up to 1800, with
`magentos projects update --max-lease-seconds`); a larger value is clamped to
that cap. Every `task_claim` and `task_renew` result carries `max_lease_seconds`
and `renew_before`: call `task_renew` before that instant. A model that spends
minutes on one generation can only call a tool between turns, so a project that
runs local models should raise the cap instead of renewing more often.

The server's MCP instructions tell the agent the working loop:

1. `task_next` claims the best ready task for the agent (highest priority, then
   oldest, prerequisites completed, requirements met; see
   [Choosing the next task](API.md#choosing-the-next-task)) and returns its
   lease and full detail in one call. Or find one with `task_list` or
   `task_get` and `task_claim` it. Keep the returned `lease_epoch`.
2. `task_renew` before `renew_before` while working.
3. Push the result commit to a branch, then `change_propose` it with the same
   `lease_epoch`. Or `task_release` the task to give up.

The same text is served as the MCP prompt `magentos_workflow`
(`prompts/list`, `prompts/get`) for harnesses that support prompts and do not
show server instructions. The two are one string in the code, so they cannot
differ.

### What to call next

A mutation's result carries `next`, the call to make after it, with arguments a
model can send as they are:

```json
{
  "lease_epoch": 1,
  "expires_at": "2026-11-11T12:05:00Z",
  "renew_before": "2026-11-11T12:03:20Z",
  "idempotency_key": "mcp-task_claim-...",
  "next": {
    "tool": "task_renew",
    "arguments": {"task_id": "...", "lease_epoch": 1},
    "before": "2026-11-11T12:03:20Z",
    "then": "change_propose"
  }
}
```

| After | `next.tool` | Fields |
|---|---|---|
| `task_next` with a task | `task_renew` | as after `task_claim`, from `claimed.lease` |
| `task_next` with `claimed: null` | `task_next` | `after_seconds` says how long to wait before asking again |
| `task_claim`, `task_renew` | `task_renew` | `arguments` carry the `lease_epoch`; `before` is `renew_before`; `then` is `change_propose` |
| `task_release` | `task_list` | `arguments` select `ready` tasks |
| `change_propose` | `change_get` | `arguments` carry the `change_id` |

`next` is a suggestion for the model, never a rule: the API enforces everything.

## Idempotency and retries

Every mutation returns the `idempotency_key` it ran under, next to the API's
response. When the agent omits the key, the server generates one
(`mcp-<tool>-<uuid>`). A failed mutation reports its key too.

When a call fails with `retryable: true`, or its outcome is unknown (for
example `API_UNREACHABLE` after a timeout), the agent retries with the same
key: the API replays the original outcome instead of acting twice. After an
uncertain `change_propose`, a retry with a new key gets `CONFLICT`, because
the task already moved on. `change_list` then shows the change the first
attempt created.

## Errors

A failed tool call returns `isError: true` with structured content:

```json
{
  "code": "STALE_LEASE",
  "message": "lease epoch is stale",
  "retryable": false,
  "http_status": 409,
  "idempotency_key": "mcp-task_renew-..."
}
```

When the API answered, `code`, `message`, and `retryable` are the API's own
([error envelope](API.md#error-envelope)), so the same failure gives the same
code through MCP and through the CLI. `retry_after_seconds` appears when the
API sent `Retry-After`. The server adds three codes of its own, and two fields
that tell a model what to do:

- **`hint`** (any error with a known remedy): one sentence naming the tool to
  call. A `STALE_LEASE` says to stop and call `task_list`; a `CONFLICT` on
  `task_renew` says the lease expired or was released, so call `task_get` and, if
  the task is `ready`, `task_claim` again; a `CONFLICT` on `change_propose` says
  to call `change_list` and never to retry under a new key; a `CONFLICT` on
  `task_next` says to call it again without a key.
- **`field`, `expected`, `received`** (`VALIDATION_FAILED` from the server's own
  argument check): the first argument that does not fit, what it should be
  (with the schema's description of it), and what it was.

| Code | `http_status` | Meaning |
|---|---|---|
| `VALIDATION_FAILED` | absent | The arguments do not match the tool's schema: a malformed UUID, a missing field, or an unknown one. Nothing was sent to the API. `field`, `expected`, and `received` say which argument and how |
| `API_UNREACHABLE` | absent | The API could not be reached or did not answer within 30 seconds. The outcome is unknown; `retryable` is `true` |
| `INTERNAL_ERROR` | the API's | The API answered with a body the server cannot decode |

A wrong type is refused, never coerced:

```json
{
  "code": "VALIDATION_FAILED",
  "message": "invalid argument `lease_epoch`. Expected: an integer. The `lease_epoch` that `task_claim` returned. Received: string \"1\".",
  "retryable": false,
  "field": "lease_epoch",
  "expected": "an integer. The `lease_epoch` that `task_claim` returned.",
  "received": "string \"1\""
}
```

`received` is `missing` for an absent required argument. For an argument the
tool does not take (a smuggled `token`, say), `expected` lists the arguments it
does take, required first, and the value is **never** echoed back.

The API's own `VALIDATION_FAILED` (a well-formed request it still refuses, such
as `result_sha` that is not a commit ID) keeps the API's message and carries no
`field`.

An unknown tool name is a JSON-RPC error (`-32602`), not a tool result.

## Implementation notes

The server uses the official Rust SDK, `rmcp`, chosen after a one-day spike
against a hand-written JSON-RPC server. These choices differ from the SDK's
defaults:

- Over HTTP the SDK's session mode is off. A tool reads the token from its own
  request (the front door stores it in the request's extensions after checking
  its shape) and derives an API client from a shared one, which reuses the
  connections but sends that token. Nothing identifies a caller except the
  token of the request in hand.

- Tools take their arguments as a raw JSON object and decode them, with the
  input schema generated from the same argument type. The SDK's own decoding
  reports a bad argument as unstructured text.
- The router is stored once and passed to `#[tool_handler]` explicitly.
- Tool return types are written out (`Result<Json<T>, CallToolResult>`). The
  `#[tool]` macro reads the output schema from the signature and does not see
  through a type alias. The server then drops those output schemas from the
  router, to keep `tools/list` inside its budget.

## Tests

- `cargo test -p magentos-mcp --lib`: the tool list, its token budget, the
  schema compaction, the argument check, and the hints.
- `cargo test -p magentos-client`: error and request mapping of the shared
  API client the tools call, against a mock API.
- `cargo test -p magentos-mcp --test stdio` and `--test http`: the real API
  in-process and the same scenarios (`tests/suite`), driven over stdio against
  one server process per agent, and over HTTP against one server shared by every
  agent. They include the conformance transcripts of
  `task_next` (a claim, an empty queue, two agents racing for different
  tasks), and the mistakes a weaker tool-caller makes (an epoch sent as a string, a missing
  epoch, a smuggled argument, a proposal before a claim, a new key after an
  uncertain proposal, a renewal after expiry, a stale epoch). Each must end in a
  structured error naming the argument or the tool to call, and none may change
  the task. The HTTP tests also cover the token check, the host check, and
  concurrent agents never acting as each other. Needs `DATABASE_URL` (see
  [local development](LOCAL_DEVELOPMENT.md)).
- `scripts/e2e.sh`: the real binaries, including MCP and CLI error parity.

## Why there is no tool to split a task

The tool list has a token budget (`the_tool_list_fits_the_token_budget`), and
the eleven tools already sit at it. An agent that plans splits through the
runner instead: it writes its subtasks in a `magentos-split` block, and the
runner calls `POST /v1/tasks/{id}/split` with the plan task's lease. Under
limits in `propose` mode that records a proposal for a person (see
`docs/SUBTASKS.md`). A tool can be added when the list is trimmed enough to
pay for it.
