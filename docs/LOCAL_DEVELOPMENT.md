# Local Development

## Prerequisites

- Rust 1.94 or newer
- Docker Desktop or Docker Engine with Docker Compose
- `curl` and `jq` for API examples

## Run the stack

Start the local dependencies and API:

```bash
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

## Quality checks

```bash
cargo fmt --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
docker compose config --quiet
```

## Stop local services

```bash
docker compose down
```

Use `docker compose down --volumes` only when intentionally discarding local PostgreSQL and MinIO data.
