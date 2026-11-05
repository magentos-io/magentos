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
# Replace MAGENTOS_SECRET_KEY in .env with: openssl rand -base64 32
docker compose up --build
```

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

## Stop local services

```bash
docker compose down
```

Use `docker compose down --volumes` only when intentionally discarding local PostgreSQL and MinIO data.
