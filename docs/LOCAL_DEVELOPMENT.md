# Local Development

## Prerequisites

- Rust 1.94 or newer
- Docker Desktop or Docker Engine with Docker Compose
- `curl` and `jq` for API examples

## Run the stack

Generate a development-only encryption root key, then start the local
dependencies and API:

```bash
cp .env.example .env
# Replace MAGENTOS_SECRET_KEY and MAGENTOS_OPERATOR_TOKEN in .env,
# each with the output of: openssl rand -base64 32
docker compose up --build
```

Every `/v1` request needs a bearer token. Point the CLI at the operator token
from `.env` (in PowerShell, `$env:MAGENTOS_TOKEN = "..."`):

```bash
export MAGENTOS_TOKEN="<MAGENTOS_OPERATOR_TOKEN from .env>"
magentos get projects
```

Agents get their own project-scoped tokens; see
[Authentication](API.md#authentication).

The local services are available on:

| Service | Address |
|---|---|
| API | `http://127.0.0.1:8080` |
| PostgreSQL | `127.0.0.1:5432` |
| NATS monitoring | `http://127.0.0.1:8222` |
| MinIO API | `http://127.0.0.1:9000` |
| MinIO console | `http://127.0.0.1:9001` |

The local PostgreSQL connection string is:

```text
postgres://magentos:magentos@127.0.0.1:5432/magentos
```

The API applies the embedded development migration on startup. Production deployments must run migrations as a controlled pre-deployment Kubernetes Job rather than relying on application startup.

## Run without Docker Compose

Start PostgreSQL with Docker:

```bash
docker run -d --name magentos-postgres \
  -e POSTGRES_DB=magentos \
  -e POSTGRES_USER=magentos \
  -e POSTGRES_PASSWORD=magentos \
  -p 127.0.0.1:5432:5432 \
  postgres:17-alpine
```

Then start the API:

```bash
DATABASE_URL='postgres://magentos:magentos@127.0.0.1:5432/magentos' \
MAGENTOS_BIND_ADDRESS='127.0.0.1:8080' \
cargo run --package magentos-api
```

Set `MAGENTOS_SECRET_KEY` to a base64-encoded 32-byte root key before starting
the API, for example with `openssl rand -base64 32`. It wraps per-credential
encryption keys and must be retained for as long as existing connection
credentials need to be read. `MAGENTOS_SECRET_KEY_VERSION` defaults to `v1`
and identifies the root key used for newly stored credentials.

Set `MAGENTOS_OPERATOR_TOKEN` too: the API refuses to start without an operator
token of at least 32 characters. Unlike the secret key it may be changed at any
restart.

Starting the API with a different key still works, but every credential stored
under the previous key then fails with `500 INTERNAL_ERROR` and the message
`credential encryption failed`. Keep the key in `.env` and do not regenerate it.

### Windows (PowerShell)

The API reads its settings from the environment and does not load `.env` itself
(only Docker Compose does). Load the key from `.env` into the session, set the
rest, and start the API in that same window, since variables do not carry over
to another terminal:

```powershell
Get-Content .env | Where-Object { $_ -match '^\s*[^#\s][^=]*=' } | ForEach-Object {
  $name, $value = $_ -split '=', 2
  Set-Item -Path "Env:$($name.Trim())" -Value $value.Trim().Trim('"', "'")
}
if (-not $env:DATABASE_URL)          { $env:DATABASE_URL = "postgres://magentos:magentos@127.0.0.1:5432/magentos" }
if (-not $env:MAGENTOS_BIND_ADDRESS) { $env:MAGENTOS_BIND_ADDRESS = "127.0.0.1:8080" }
cargo run --package magentos-api
```

In a second window, point the CLI at it with
`$env:MAGENTOS_API_URL = "http://127.0.0.1:8080"`, and use `curl.exe` rather than
`curl`, which PowerShell aliases to another command. Do not start the API with
`docker compose up` when a PostgreSQL container already uses port 5432.

The API executable is locked while it runs, so stop it with `Ctrl+C` before
rebuilding.

## Quality checks

The storage integration tests run against a real PostgreSQL. Point `DATABASE_URL` at a server whose role may create databases (the local PostgreSQL above qualifies); each test creates and migrates its own temporary database, so it never touches your development data.

```bash
export DATABASE_URL='postgres://magentos:magentos@127.0.0.1:5432/magentos'
cargo fmt --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
docker compose config --quiet
```

Without `DATABASE_URL`, `cargo test --workspace` fails in `magentos-storage`.

## End-to-end run

`scripts/e2e.sh` drives the real `magentos-api`, `magentos-cli`, and
`magentos-mcp` binaries through organizations, connections, leases, change
proposals, MCP tool calls (with the same error codes as the CLI), and a
repository connection switch. It runs against a throwaway database and a fake GitHub, so
it never touches real GitHub or your development data:

```bash
docker compose up -d postgres
scripts/e2e.sh
```

It needs bash (Git Bash on Windows), curl, and Python 3.9 or later; it builds
the binaries first. The script creates a database named `magentos_e2e_*` on the
server in `E2E_ADMIN_DATABASE_URL` (by default the Compose PostgreSQL), starts
the API on a free port with a random `MAGENTOS_SECRET_KEY` and operator token,
registers two agents with their own tokens, prints one line per
check, and exits non-zero if any fails. It drops the database and its work
directory under `target/e2e/` afterwards. Useful variables:

| Variable | Effect |
|---|---|
| `E2E_SKIP_BUILD=1` | Reuse the binaries already in `target/debug` |
| `E2E_KEEP=1` | Keep the database and `target/e2e/<run>/` (API log, fake log) for inspection |
| `E2E_ADMIN_DATABASE_URL` | Server on which to create the throwaway database |
| `E2E_PSQL` | Command that runs `psql` on that server; default: a local `psql`, else the one in the Compose container |

`scripts/fake_github.py` is the fake GitHub: an in-memory commit graph that
serves refs, compare, pull requests, check runs, and SHA-pinned merges the way
the GitHub adapter expects, with a control API under `/_fake` to push commits,
move branches, add check runs, and read a log of the requests it received. It
uses the Python standard library only and can run on its own:

```bash
python scripts/fake_github.py --port 9999 --token test-token
```

A GitHub connection reaches it with `--provider-config '{"base_url": "http://127.0.0.1:9999"}'`,
which the API accepts only when started with
`MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS=1`. The module docstring lists the control
routes.

`scripts/mcp_call.py` is the script's MCP client: it starts `magentos-mcp`,
calls one tool over stdio, and fails if standard output carries anything but
JSON-RPC.

The `magentos-mcp` integration tests (`crates/magentos-mcp/tests/stdio.rs`) run
the API in-process and drive two server processes over stdio; like the other
database tests, they need `DATABASE_URL`.

## Stop local services

```bash
docker compose down
```

Use `docker compose down --volumes` only when intentionally discarding local PostgreSQL and MinIO data.
