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
# Replace MAGENTOS_SECRET_KEY, MAGENTOS_IDENTITY_SECRET_KEY, and
# MAGENTOS_OPERATOR_TOKEN in .env, each with the output of: openssl rand -base64 32
docker compose up --build
```

Every `/v1` request needs a bearer token, which the API has the
[identity service](IDENTITY.md) check. Point the CLI at the operator token
from `.env` (in PowerShell, `$env:MAGENTOS_TOKEN = "..."`):

```bash
export MAGENTOS_TOKEN="<MAGENTOS_OPERATOR_TOKEN from .env>"
magentos get projects
```

Or keep it with `magentos login --with-token`, which reads it from standard
input. Once an identity provider is configured, people sign in with
`magentos login` instead (see
[Signing in from the CLI](IDENTITY.md#signing-in-from-the-cli)).

Agents get their own project-scoped tokens; see
[Authentication](API.md#authentication).

The local services are available on:

| Service | Address |
|---|---|
| API | `http://127.0.0.1:8080` |
| Identity service (also at `/identity` on the API) | `http://127.0.0.1:8085` |
| PostgreSQL | `127.0.0.1:5432` |
| NATS monitoring | `http://127.0.0.1:8222` |
| MinIO API (`--profile storage`) | `http://127.0.0.1:9000` |
| MinIO console | `http://127.0.0.1:9001` |

### With portless

[portless](https://portless.sh) (Node.js 24 or later) gives each HTTP
service a stable name instead of a port, served over HTTPS with a certificate
it trusts locally. Start the stack through it, and point the public URL at
the API's name so sign-ins come back through portless:

```bash
npm install -g portless
echo "MAGENTOS_PUBLIC_URL=https://api.magentos.localhost" >> .env
portless compose up --build -d     # first run: creates the certificate, may ask for sudo
export MAGENTOS_API_URL=https://api.magentos.localhost
portless compose down              # stops the stack and removes its routes
```

| Service | Address |
|---|---|
| API | `https://api.magentos.localhost` |
| Identity service (also at `/identity` on the API) | `https://identity.magentos.localhost` |
| Web console | `https://web.magentos.localhost` |
| CLI downloads | `https://downloader.magentos.localhost` |
| NATS monitoring | `https://nats.magentos.localhost` |
| MCP (`--profile mcp`) | `https://mcp.magentos.localhost` |
| MinIO API and console (`--profile storage`) | `https://9000.minio.magentos.localhost`, `https://9001.minio.magentos.localhost` |
| PostgreSQL, NATS clients | `127.0.0.1:5432`, `127.0.0.1:4222`, as without portless |

The names end in the Compose project, the directory's name, so a checkout in
another directory gets other names; `-p magentos` keeps these. Start the
stack with `portless compose` each time: a plain `docker compose up`
publishes the original ports again. The web console's name may receive
sign-ins (`MAGENTOS_CONSOLE_URL`), and the MCP server accepts its name
(`MAGENTOS_MCP_ALLOWED_HOSTS`).

The local PostgreSQL connection string is:

```text
postgres://magentos:magentos@127.0.0.1:5432/magentos
```

The API applies the embedded development migration on startup. Production deployments must run migrations as a controlled pre-deployment Kubernetes Job rather than relying on application startup.

### The CLI in Docker

Without a Rust toolchain, run the command line client from its own image. It
reaches the `api` service and signs in with `MAGENTOS_OPERATOR_TOKEN` from `.env`:

```bash
docker compose run --rm cli health
docker compose run --rm cli organizations create --name example
```

### The web shell

The console can open a terminal running the command line in a container of
its own, the opt-in `shell` service; see [SHELL.md](SHELL.md):

```bash
MAGENTOS_SHELL_ENABLED=true docker compose --profile shell up -d --build shell api
```

### Scoped secrets

OpenBao, which keeps the values of the secrets agents receive, is the opt-in
`secrets` profile; see [SECRETS.md](SECRETS.md#local-stack):

```bash
echo "MAGENTOS_OPENBAO_SEAL_KEY=$(openssl rand -hex 32)" >> .env
echo "MAGENTOS_SECRETS_BACKEND=openbao" >> .env
docker compose --profile secrets up -d
```

### Download the CLI

The `downloader` service (`downloader` target of the `Dockerfile`,
files in `docker/downloader/`) serves the command line client to other
machines on http://127.0.0.1:8082/. It is opt-in (the `downloader` profile),
because it cross-compiles the CLI six times: `docker compose up --build` does
not build it. Naming the service builds or restarts it, alone or with the stack:

```bash
docker compose up --build downloader
```

It builds `magentos-cli` in two flavours: `cli`, with the default features,
and `tui`, with the terminal console and the [runner](RUNNER.md) (`--features
tui,runner`, like released binaries). Each comes as a static Linux binary
(x86_64 and arm64, musl) and a Windows x86_64 one, with its SHA-256 next to it:
`/downloads/<cli|tui>/<linux-x86_64|linux-arm64|windows-x86_64>/magentos[.exe]`.
The scripts check that SHA-256 and install the binary as `magentos`:

```bash
# Linux, into ~/.local/bin (--dir DIR to change it)
curl -fsSL http://127.0.0.1:8082/install.sh | sh
curl -fsSL http://127.0.0.1:8082/install.sh | sh -s -- --tui
```

```powershell
# Windows, into %LOCALAPPDATA%\Programs\magentos, added to the user PATH
irm http://127.0.0.1:8082/install.ps1 | iex
$env:MAGENTOS_FLAVOR = "tui"; irm http://127.0.0.1:8082/install.ps1 | iex
```

The page and the scripts name the address they were fetched from, using
`X-Forwarded-Proto` when an ingress terminates TLS; `MAGENTOS_DOWNLOAD_URL`
overrides it. There is no macOS build: macOS needs Apple's SDK to cross-compile.
Use the `macos-arm64` asset of a GitHub release or `cargo install`.

### Image build time

A cold build of every image takes 15 to 20 minutes, mostly Rust compilation.
Three choices keep rebuilds short:

- **Cache mounts.** The Rust `RUN` steps of the `Dockerfile` and of
  `docker/shell/Dockerfile` keep Cargo's registry and `target/` in BuildKit
  cache mounts (`# syntax=docker/dockerfile:1` enables them). A source change
  recompiles the workspace crates, not the dependencies. A cache mount is not
  part of the image, so each step copies its binaries out of `target/`
  (`/out`, or `/dist`) in the same `RUN`, and later stages copy from there, never
  from `/workspace/target`. The caches are named: `magentos-target` is shared by
  the `builder` stage and the shell image, `magentos-dist-target` belongs to
  `dist-builder`. The first build after `docker builder prune` is cold again.
- **No release builds by default.** The `downloader` service, whose
  `dist-builder` stage cross-compiles the CLI for three targets in two flavours,
  is behind the `downloader` compose profile. Build it when you need the
  downloads (`docker compose up --build downloader`) and for releases.
- **Name what you build.** `docker compose build api identity worker` or
  `docker build --target api .` builds only what you ask for.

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

Set `MAGENTOS_IDENTITY_URL` too, to a running [identity service](IDENTITY.md#local-development)
(`http://127.0.0.1:8085`): the API refuses to start without it, and checks
every bearer token against it. The operator token,
`MAGENTOS_OPERATOR_TOKEN`, is the identity service's setting now. Set
`MAGENTOS_NATS_URL` and `MAGENTOS_EMBEDDED_WORKER=1` (or run the worker) so
the identity service learns of the agents you create.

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

`scripts/dev-api.ps1` does all of this in one command: it loads `.env`, fills in
the development defaults (database, bind address, GitHub OAuth endpoints and
callbacks, the embedded worker), starts PostgreSQL with Docker, builds the web
console when `web/dist` is missing, refuses to start on a busy port, and runs
`cargo run --package magentos-api --features console`. It prints a summary
without secrets. A variable already set in the session wins over `.env`, and
`.env` wins over the script's defaults.

```powershell
.\scripts\dev-api.ps1                 # everything
.\scripts\dev-api.ps1 -BuildWeb       # rebuild the web console first
.\scripts\dev-api.ps1 -DryRun         # check the setup, do not start the API
.\scripts\dev-api.ps1 -SkipDocker     # PostgreSQL already runs
```

In a second window, point the CLI at it with
`$env:MAGENTOS_API_URL = "http://127.0.0.1:8080"`, and use `curl.exe` rather than
`curl`, which PowerShell aliases to another command. Do not start the API with
`docker compose up` when a PostgreSQL container already uses port 5432.

The API executable is locked while it runs, so stop it with `Ctrl+C` before
rebuilding.

## Browser clients and live updates

The [web console](WEB.md) needs no CORS setting: the API serves it from its own
origin, and its development server forwards `/v1` to the API. Another page
served from another origin needs that origin allowed. Set it in `.env` for Docker Compose, or export it before
`cargo run`:

```bash
MAGENTOS_CORS_ALLOWED_ORIGINS='http://localhost:5173'
```

Several origins are separated by commas. The API refuses to start on a value
that is not an exact origin; see [Browser clients](API.md#browser-clients).

To watch changes arrive live, follow the change log stream:

```bash
magentos logs watch
```

Each committed transaction prints as one line of JSON. See
[Streaming the change log](API.md#streaming-the-change-log) for resuming,
filtering, and reading the stream with `curl`.

## Git proxy

With `MAGENTOS_GIT_MIRROR_DIR` set, as in `compose.yaml`, agents clone and push
through `http://localhost:8080/git/<repository_id>.git` with their agent token.
`magentos agents enroll` adds that remote as `magentos`. Without Docker, set the
variable to any writable directory, such as `.magentos/git-mirrors`, and keep
`git` on the `PATH`. See [GIT_PROXY.md](GIT_PROXY.md) for the rules a push must
satisfy and the other `MAGENTOS_GIT_*` variables.

## Quality checks

The storage integration tests run against a real PostgreSQL. Point `DATABASE_URL` at a server whose role may create databases (the local PostgreSQL above qualifies); each test creates and migrates its own temporary database, so it never touches your development data.

```bash
export DATABASE_URL='postgres://magentos:magentos@127.0.0.1:5432/magentos'
cargo xtask check
```

`cargo xtask check` runs what CI runs, in the same order. Without
`DATABASE_URL`, the tests fail in `magentos-storage`: `cargo xtask check --no-test`
runs the rest. See [working with coding agents](AGENT_HARNESS.md) for every
step and what each one enforces.

### Build speed

Three choices keep the build short ([ADR 0013](adr/0013-build-strategy.md)):

- Each crate links one integration test binary, `tests/it/main.rs`: a new
  test file is a module there. Run one module with
  `cargo test -p magentos-storage --test it tasks::`.
- Run every opt-in feature in one invocation. A `--package … --features …`
  run after a workspace build compiles a hundred dependencies again:
  `cargo test --workspace --features magentos-api/console` reuses them.
- Debug builds keep line tables only. For a debugger session that shows
  variables, build with `CARGO_PROFILE_DEV_DEBUG=full`.

## Set up a working copy

With the stack running and the operator token in `MAGENTOS_TOKEN`, two commands
bind a clone of a GitHub repository to Magentos and make an agent ready to work
in it:

```bash
magentos init --github acme/app
magentos agents enroll claude-1 --harness claude-code --model claude-sonnet-5-5
```

`init` finds or creates the organization (`--org`, default the repository
owner), the project (`--project`, default the repository name), a GitHub
connection, and the repository, and writes their IDs to
`.magentos/project.json`, which holds no secret. Without `--connection-id` it
reuses an active GitHub connection of the organization, or authorizes a new one
with the OAuth device flow: it prints a code to enter on GitHub and waits. Each
resource is looked up by name before it is created, under a key derived from
that name, so running `init` again, or twice at once, creates nothing twice.
Lookups are narrowed on the server (projects of the organization, repositories
of the project) and read 200 at most; when a page is full without the resource,
`init` stops rather than risk a duplicate. `--organization-id` names an
organization directly.

`enroll` is described in [Agents and tokens](API.md#agents-and-tokens): it
writes the token to the git-ignored `.env` and the MCP configuration to
`.mcp.json`. Load `.env` into the harness's environment, then start it.

To let the runner drive several harnesses instead, enrol a numbered set of
agents and start it (the CLI must be built with the `runner` feature):

```bash
magentos agents enroll claude --count 3 --harness claude-code --model claude-sonnet-5-5
magentos run --check
magentos run --agents 3
```

The runner clones the repositories through the [Git proxy](#git-proxy), so it
must be enabled and the repository connected, which `init` does. It claims the
tasks of every repository of the project; `--repository <id>` keeps it to one.

[The agent runner](RUNNER.md) describes the sessions, the leases they keep, and
their configuration.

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

The `magentos-mcp` integration tests (`crates/front-ends/magentos-mcp/tests/stdio.rs` and
`http.rs`) run the API in-process and drive the same scenarios over stdio (one
server process per agent) and over HTTP (one server for all agents); like the
other database tests, they need `DATABASE_URL`.

To serve agents over Streamable HTTP, run `magentos-mcp --transport http`, or
`docker compose --profile mcp up mcp`, which publishes it on
`127.0.0.1:8090` (endpoint `http://127.0.0.1:8090/mcp`). Port 8090 is not used
by the rest of the stack; see [MCP](MCP.md#streamable-http).

## Worker

`magentos-worker` drains the PostgreSQL outbox: the work Magentos does after a
request has committed, outside any transaction. It claims the rows queued for
its destination, `io.magentos.integration`, runs the handler registered for
each event type, and records the outcome. A failed attempt is retried with
exponential backoff. A row whose attempts run out is dead-lettered and never
claimed again.

Delivery is at least once, so every handler is idempotent. Any number of
workers may run at once, because claims skip each other's rows. A worker
records an outcome only while its claim is live. If its visibility timeout
lapses, another worker redelivers the row, and the first one can no longer
settle it. The worker's writes appear in the change log with
`actor_kind = 'worker'` and a request id of
`mrn:io.magentos:delivery:<uuid>:<attempt>`.

The worker integrates proposed changes: it handles
`io.magentos.change.proposed.v1` and `io.magentos.change.approved.v1` by
opening a pull request, recording the host's checks as evidence, and merging
once the repository's policy is met (see
[Integrating a change](API.md#integrating-a-change)). It calls the Git host
with the repository connection's credential, so the connection's token needs
to read and write pull requests and read checks. For a Git host on a private
network, set `MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS=1` for the worker as for the
API. While checks run, a delivery is postponed rather than retried: it does
not move toward the dead letters.

Run it with Docker Compose (the `worker` service), or on its own:

```bash
export DATABASE_URL='postgres://magentos:magentos@127.0.0.1:5432/magentos'
export MAGENTOS_SECRET_KEY="<MAGENTOS_SECRET_KEY from .env>"
cargo run --package magentos-worker            # poll until Ctrl+C or SIGTERM
cargo run --package magentos-worker -- --once  # handle every due row once, then exit
```

The worker decrypts connection credentials, so it needs **the same**
`MAGENTOS_SECRET_KEY` (and `MAGENTOS_SECRET_KEY_VERSION`) as the API. The rule
that this key must never change applies to the worker too. Like the API, the
worker applies the embedded development migrations on startup; concurrent runs
are serialized.

For a single-process setup, start the API with `MAGENTOS_EMBEDDED_WORKER=true`.
The worker then runs inside the API process, on the API's database pool. Do not
also run a separate worker unless you want two, which is safe but rarely
useful. On shutdown, the API finishes its requests and the worker finishes its
handlers in flight before the process exits.

Both forms read these settings:

| Variable | Default | Meaning |
|---|---|---|
| `MAGENTOS_WORKER_CONCURRENCY` | `4` | Rows claimed per batch, handled at once |
| `MAGENTOS_WORKER_POLL_INTERVAL_SECONDS` | `1` | Pause after a claim that found nothing due |
| `MAGENTOS_WORKER_VISIBILITY_TIMEOUT_SECONDS` | `60` | How long a claim lasts; a handler gets 90% of it |
| `MAGENTOS_WORKER_MAX_ATTEMPTS` | `8` | Attempts before a row is dead-lettered |
| `MAGENTOS_WORKER_RETRY_INITIAL_SECONDS` | `5` | Delay after the first failure; it doubles after each one |
| `MAGENTOS_WORKER_RETRY_MAX_SECONDS` | `600` | Longest delay between two attempts |
| `MAGENTOS_WORKER_LEASE_SWEEP_SECONDS` | `30` | How often lapsed leases are recorded as `io.magentos.task.lease_expired.v1` |
| `MAGENTOS_WORKER_ATTEMPT_RETENTION_DAYS` | `7` | How long the output and activity of attempts are kept |
| `MAGENTOS_WORKER_PLACEMENT_SECONDS` | `15` | How often the planner reserves ready tasks for runner slots (see [PLACEMENT.md](PLACEMENT.md)) |
| `MAGENTOS_WORKER_ANALYTICS_URL` | unset | The analytics service the planner reads estimates from; without it, estimates are neutral |
| `MAGENTOS_WORKER_ANALYTICS_TOKEN` | unset | The [service key](IDENTITY.md#service-keys) it reads them with (`magentos service-keys issue --name placement-planner --scope analytics-read`), set with the URL |

### Event bus

With `MAGENTOS_NATS_URL`, the worker (in either form) also publishes every
recorded event to NATS JetStream, for services outside the control plane such
as the identity service. On startup it creates the stream if it is missing;
an existing stream keeps its own settings. Without the variable, no event is
published and the rows wait in the outbox, so turning the bus on later
publishes the history first.

| Variable | Default | Meaning |
|---|---|---|
| `MAGENTOS_NATS_URL` | unset (bus off) | NATS server, such as `nats://127.0.0.1:4222` |
| `MAGENTOS_EVENT_STREAM` | `MAGENTOS_EVENTS` | JetStream stream holding every `io.magentos.>` subject |
| `MAGENTOS_EVENT_RETENTION_DAYS` | `30` | How long the stream keeps an event |

Each message is a [CloudEvents 1.0](https://cloudevents.io) event in structured
JSON, published on the subject named by its type:

```json
{
  "specversion": "1.0",
  "id": "42",
  "source": "/io.magentos/control-plane",
  "type": "io.magentos.organization.created.v1",
  "subject": "mrn:io.magentos:organization:0d6d3ecf-1ac0-49db-a22d-504d03e1bc44",
  "time": "2026-11-20T12:00:00Z",
  "datacontenttype": "application/json",
  "aggregatetype": "organization",
  "aggregateid": "0d6d3ecf-1ac0-49db-a22d-504d03e1bc44",
  "sequence": 1,
  "data": { "name": "acme" }
}
```

`id` is the event's position in the history and also the JetStream message id,
so JetStream drops a redelivery within an hour. Delivery is still at least
once and in no guaranteed order: a consumer applies each `id` once and orders
one aggregate's events by `sequence`. Watch the stream with the NATS CLI:

```bash
nats --server nats://127.0.0.1:4222 sub 'io.magentos.>'
```

Inspect dead letters, and once the cause is fixed, send one back:

```sql
SELECT o.id, e.event_type, e.aggregate_id, o.attempts, o.last_error, o.dead_lettered_at
FROM outbox o JOIN events e ON e.id = o.event_id
WHERE o.dead_lettered_at IS NOT NULL;

UPDATE outbox
SET dead_lettered_at = NULL, attempts = 0, last_error = NULL, next_attempt_at = now()
WHERE id = '<row id>';
```

## Stop local services

```bash
docker compose down
```

Use `docker compose down --volumes` only when intentionally discarding local PostgreSQL and MinIO data.
