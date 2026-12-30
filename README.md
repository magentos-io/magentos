# Magentos

Magentos is a Rust-based control plane for coordinating AI coding agents working in Git repositories.

The initial foundation provides:

- a Cargo workspace with contracts, domain, storage, API, client, CLI, console, MCP, and worker crates;
- PostgreSQL-backed organizations, users, projects, repositories, Git connections, tasks, and task leases;
- nested groups of users inside organizations, and key/value tags on projects, repositories, and tasks;
- tasks that resolve to their repository's owner and Git connection, with optional tracker links;
- bearer-token authentication: an operator token, and per-agent tokens scoped to one project, hashed at rest and revocable; the lease holder is the authenticated agent;
- lease claim, renew, and release fenced by monotonic epochs for stale-worker rejection;
- proposed changes: an agent that holds a lease publishes a branch, and Magentos checks with the Git host that the branch carries the proposed commit and builds on the task's base before it records the change;
- a GitHub adapter that can also open pull requests, read check runs, and merge only a pinned commit (not exposed through the API yet);
- an Axum API, a Rust CLI, and an MCP server (stdio or Streamable HTTP) through which Claude Code, Codex CLI, and Cursor agents claim tasks and propose changes with their own token ([MCP](docs/MCP.md));
- an operator console, `magentos tui`, that shows what needs you and acts on tasks, live from the change log ([Console](docs/TUI.md));
- the same console in a browser, a React app the API serves from its own origin ([Web console](docs/WEB.md));
- a worker that drains the PostgreSQL outbox with fenced claims, backoff, and dead letters, as its own process or inside the API, and publishes every event to NATS JetStream ([Worker](docs/LOCAL_DEVELOPMENT.md#worker));
- an identity service with its own database that signs the short-lived access tokens every other service verifies, the foundation for SSO sign-in ([Identity](docs/IDENTITY.md));
- roles held on organizations and projects, one decision behind every route ([Authorization](docs/AUTHORIZATION.md));
- secrets scoped to an organisation, a user, or a project, kept in OpenBao and handed to the runner holding a task's lease, with checks-only or harness exposure and redacted logs ([Secrets](docs/SECRETS.md));
- resource names (`mrn:io.magentos:<resource>:<uuid>`), event types, and queues all live in the `io.magentos` namespace;
- Docker Compose services for PostgreSQL, NATS JetStream, MinIO, OpenBao, the API, and the worker.

## Local development

Start the local dependencies:

```bash
docker compose up --build
```

In a second terminal, create an organization, then a project it owns:

```bash
export MAGENTOS_TOKEN="<MAGENTOS_OPERATOR_TOKEN from .env>"
cargo run --package magentos-cli -- organizations create --name example
cargo run --package magentos-cli -- projects create --name example \
  --owner-type organization --owner-id <organization-id>
```

A task, its lease, and its Git connection are covered in [API conventions](docs/API.md#tasks-and-the-authority-chain).

Check the API:

```bash
cargo run --package magentos-cli -- health
```

## Demo

[`demo/`](demo/README.md) is a presentation site with the web console running on fake data, deployable on Vercel without a backend.

## Validation

```bash
(cd web && npm ci)   # once, for the web console's checks
cargo xtask check    # fmt, clippy, architecture, tests, Compose, and web/ when it changed
```

See the [architecture](docs/ARCHITECTURE.md) (`cargo xtask docs serve` draws it from the code), [local development](docs/LOCAL_DEVELOPMENT.md), [deployment](docs/DEPLOYMENT.md) (Docker, Kubernetes, AWS), [API conventions](docs/API.md), [MCP](docs/MCP.md), [console](docs/TUI.md), [web console](docs/WEB.md), and [contributor guidance](CONTRIBUTING.md) for setup and implementation rules.

## License

Magentos is licensed under the [Apache License 2.0](LICENSE).
