# Magentos Contributor Context

## Project

Magentos is a Rust control plane for AI coding agents working in existing Git repositories. It coordinates tasks, leases, isolated execution, evidence, and policy-controlled Git integration.

The initial architecture targets Docker/Kubernetes deployments with PostgreSQL as the authoritative coordination store, NATS JetStream for durable asynchronous events, Git for source history, and S3-compatible storage for artifacts.

## Code organization

- `crates/magentos-contracts`: versioned shared identifiers, requests, responses, and validation.
- `crates/magentos-domain`: state machines and domain invariants.
- `crates/magentos-storage`: PostgreSQL transactions and persistence.
- `crates/magentos-api`: Axum REST API.
- `crates/magentos-cli`: terminal client.
- `crates/magentos-client`: Rust client for the REST API, shared by the CLI, the MCP adapter, and future consoles: connection settings, typed calls, the error envelope, idempotency keys, and the change log stream. Clients never touch the database.
- `crates/magentos-ops`: catalog of user-facing operations (release, delete, tags): their capability, how dangerous they are, idempotency keys, and the typed call, shared by the CLI and the console.
- `crates/magentos-tui`: operator console behind the CLI's `tui` feature: `core` (state and update, no I/O), `ui` (ratatui), `runtime` (terminal and effects).
- `crates/magentos-worker`: outbox worker; runs handlers outside any transaction, as its own process or inside the API.
- `migrations`: PostgreSQL schema migrations.
- `docs`: local-development, API, and contributor documentation.

Keep application rules out of HTTP handlers, CLI commands, and future MCP/Web UI adapters. Put reusable validation in contracts, state transitions in domain code, and database behavior in storage.

## Engineering rules

- Use typed IDs and structured errors at module boundaries.
- Keep every identifier in the `io.magentos` namespace: resource names are `mrn:io.magentos:<resource>:<uuid>`, event types `io.magentos.<aggregate>.<event>.v<n>`, outbox destinations and labels `io.magentos.<name>`.
- Require idempotency keys for mutation endpoints and persist/replay their durable outcomes.
- Use PostgreSQL transactions for state transitions, leases, evidence acceptance, and accepted-ref changes.
- Keep model calls, Git commands, artifact uploads, and validation execution outside database transactions.
- Open every writing transaction with `Store::begin_change` so the change log can attribute it, and give every new state table a `record_change` trigger that strips secret columns.
- Treat runners as untrusted. Do not grant them repository-wide or protected-ref credentials.
- Add focused tests for new validation, state-machine, idempotency, recovery, or concurrency behavior.

## Validation

Run before committing:

```bash
cargo fmt --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --package magentos-cli --features tui --all-targets -- -D warnings
docker compose config --quiet
```

## Commit messages

Do not create a commit unless the user explicitly requests one. Do not add a `Co-authored-by` trailer unless the user explicitly requests it.

Before creating a requested commit, ensure user-facing or developer-facing documentation is added or updated for the change. If no documentation is necessary, state why before committing.

Use Conventional Commits:

```text
feat(scope): concise imperative summary
fix(scope): concise imperative summary
docs(scope): concise imperative summary
refactor(scope): concise imperative summary
test(scope): concise imperative summary
chore(scope): concise imperative summary
```

Use a meaningful scope such as `api`, `storage`, `contracts`, `cli`, `infra`, or `docs`. Keep the summary lower-case, imperative, and under 72 characters.
