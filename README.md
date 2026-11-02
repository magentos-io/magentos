# Magentos

Magentos is a Rust-based control plane for coordinating AI coding agents working in Git repositories.

The initial foundation provides:

- a Cargo workspace with contracts, domain, storage, API, and CLI crates;
- PostgreSQL-backed projects, repositories, tasks, and task leases;
- protected lease epochs for stale-worker rejection;
- an Axum API and a Rust CLI;
- Docker Compose services for PostgreSQL, NATS JetStream, MinIO, and the API.

## Local development

Start the local dependencies:

```bash
docker compose up --build
```

In a second terminal, create a project:

```bash
cargo run --package magentos-cli -- project create --name example
```

Check the API:

```bash
cargo run --package magentos-cli -- health
```

## Validation

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [local development](docs/LOCAL_DEVELOPMENT.md), [API conventions](docs/API.md), and [contributor guidance](CONTRIBUTING.md) for setup and implementation rules.
