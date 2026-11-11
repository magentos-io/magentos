# MCP Server

`magentos-mcp` lets a coding agent (Claude Code, OpenAI Codex CLI, Cursor) drive
Magentos through the [Model Context Protocol](https://modelcontextprotocol.io)
over stdio. The agent's client starts the binary as a child process; the binary
calls the Magentos API with the agent's own token.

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

## Tools

| Tool | API call | Arguments (required in bold) |
|---|---|---|
| `task_list` | `GET /v1/tasks` | `repository_id`, `status`, `tag`, `limit` |
| `task_get` | `GET /v1/tasks/{task_id}` | **`task_id`** |
| `task_claim` | `POST /v1/tasks/{task_id}/claim` | **`task_id`**, `requested_lease_seconds`, `idempotency_key` |
| `task_renew` | `POST /v1/tasks/{task_id}/renew` | **`task_id`**, **`lease_epoch`**, `requested_lease_seconds`, `idempotency_key` |
| `task_release` | `POST /v1/tasks/{task_id}/release` | **`task_id`**, **`lease_epoch`**, `idempotency_key` |
| `change_propose` | `POST /v1/tasks/{task_id}/changes` | **`task_id`**, **`lease_epoch`**, **`result_sha`**, **`branch`**, `idempotency_key` |
| `change_get` | `GET /v1/changes/{change_id}` | **`change_id`** |
| `change_list` | `GET /v1/changes?task_id=` | **`task_id`** |

There is no shell, SQL, credential, URL, or ref tool. Input and output schemas
are generated from the contract types in `magentos-contracts`, and every tool
refuses arguments its schema does not list.

`requested_lease_seconds` is optional. Left out, it asks for the longest lease the
project allows (300 seconds unless the operator raised it, up to 1800, with
`magentos projects update --max-lease-seconds`); a larger value is clamped to
that cap. Every `task_claim` and `task_renew` result carries `max_lease_seconds`
and `renew_before`: call `task_renew` before that instant. A model that spends
minutes on one generation can only call a tool between turns, so a project that
runs local models should raise the cap instead of renewing more often.

The server's MCP instructions tell the agent the working loop:

1. Find a ready task (`task_list` or `task_get`) and `task_claim` it. Keep the
   returned `lease_epoch`.
2. `task_renew` before `expires_at` while working.
3. Push the result commit to a branch, then `change_propose` it with the same
   `lease_epoch`. Or `task_release` the task to give up.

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
API sent `Retry-After`. The server adds three codes of its own:

| Code | `http_status` | Meaning |
|---|---|---|
| `VALIDATION_FAILED` | absent | The arguments do not match the tool's schema: a malformed UUID, a missing field, or an unknown one. Nothing was sent to the API |
| `API_UNREACHABLE` | absent | The API could not be reached or did not answer within 30 seconds. The outcome is unknown; `retryable` is `true` |
| `INTERNAL_ERROR` | the API's | The API answered with a body the server cannot decode |

An unknown tool name is a JSON-RPC error (`-32602`), not a tool result.

## Implementation notes

The server uses the official Rust SDK, `rmcp`, chosen after a one-day spike
against a hand-written JSON-RPC server. Three choices differ from the SDK's
defaults:

- Tools take their arguments as a raw JSON object and decode them, with the
  input schema generated from the same argument type. The SDK's own decoding
  reports a bad argument as unstructured text.
- The router is stored once and passed to `#[tool_handler]` explicitly.
- Tool return types are written out (`Result<Json<T>, CallToolResult>`). The
  `#[tool]` macro reads the output schema from the signature and does not see
  through a type alias.

## Tests

- `cargo test -p magentos-mcp --lib`: the tool list and its schemas.
- `cargo test -p magentos-client`: error and request mapping of the shared
  API client the tools call, against a mock API.
- `cargo test -p magentos-mcp --test stdio`: the real API in-process and two
  server processes driven over stdio. Needs `DATABASE_URL` (see
  [local development](LOCAL_DEVELOPMENT.md)).
- `scripts/e2e.sh`: the real binaries, including MCP and CLI error parity.
