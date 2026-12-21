# Magentos Contributor Context

## Project

Magentos is a Rust control plane for AI coding agents working in existing Git repositories. It coordinates tasks, leases, isolated execution, evidence, and policy-controlled Git integration.

The initial architecture targets Docker/Kubernetes deployments with PostgreSQL as the authoritative coordination store, NATS JetStream for durable asynchronous events, Git for source history, and S3-compatible storage for artifacts.

## Code organization

Crates sit in `crates/<layer>/<package>/`, grouped by the layers whose dependency rules `xtask/tests/architecture.rs` enforces; a new crate goes in its layer's folder and in the lists of `xtask/src/layers.rs`, which that test and `cargo xtask docs` (the architecture explorer) share. Manifests take workspace crates with `<crate>.workspace = true`: only the root `Cargo.toml` names their folders.

### `crates/core`: pure, no I/O, used by every other crate

- `magentos-contracts`: versioned shared identifiers, requests, responses, and validation.
- `magentos-domain`: state machines and domain invariants.

### `crates/server`: the control plane, which owns its database

- `magentos-api`: Axum REST API. It holds no credential: it accepts access tokens, has the identity service exchange any other bearer, and forwards `/identity/*` to it.
- `magentos-storage`: PostgreSQL transactions and persistence.
- `magentos-providers`: adapters for external providers behind registries: `TrackerAdapter` reads issues from trackers (GitHub today), `GitHostAdapter` inspects and acts on branches, pull requests, checks, and code (GitHub today). They hold no credentials of their own, normalize results to the contracts, perform network I/O, and must never run while a database transaction is open. Used by the API and the worker. `SecretStore` keeps the values of scoped secrets (OpenBao today, see `docs/SECRETS.md`) and is the exception: it logs in with the deployment's own vault credentials, which the API's configuration hands it.
- `magentos-worker`: outbox worker; runs handlers outside any transaction, as its own process or inside the API.

### `crates/identity`: the identity service, with its own database, and the token checks every service shares

- `magentos-identity`: the identity service (see `docs/IDENTITY.md`): a microservice with its own database, `magentos_identity`, and its own root key. It alone holds credentials and signs access tokens, with rotating Ed25519 keys it publishes as a JWKS. It never uses `magentos-storage` or the control plane's database; it learns about the control plane from events. Migrations are in `migrations/identity/`, and writes open with its own `db::begin_change`.
- `magentos-auth-token`: access tokens of the identity service: their claims, signing (identity only), and the verifier every other service uses, which checks Ed25519 JWTs against the cached JWKS without calling the identity service per request; its `Authenticator` also exchanges credentials, and its `testing` feature is a stand-in identity service for tests. Needs no database.

### `crates/analytics`: the analytics service, with its own database

- `magentos-analytics`: metrics and estimates over what happens in Magentos (see `docs/ANALYTICS.md`): a microservice with its own database, `magentos_analytics`, that learns everything from events and never reads another service's database. Migrations are in `migrations/analytics/`, and writes open with its own `db::begin_change`. Nothing depends on it: other services call it over HTTP and work without it.
- `magentos-analytics-client`: how other services call analytics: typed queries over HTTP with the contracts only, answers kept for a while, and `None` whenever the service is away, refuses, or lags more than the caller accepts, so the caller falls back to what it does without analytics.

### `crates/front-ends`: the REST API's clients, which never touch a database

- `magentos-client`: Rust client for the REST API, shared by the CLI, the MCP adapter, and future consoles: connection settings, typed calls, the error envelope, idempotency keys, and the change log stream. Clients never touch the database.
- `magentos-ops`: catalog of user-facing operations (release, delete, tags): their capability, how dangerous they are, idempotency keys, and the typed call, shared by the CLI and the console.
- `magentos-cli`: terminal client.
- `magentos-tui`: operator console behind the CLI's `tui` feature: `core` (state and update, no I/O), `ui` (ratatui), `runtime` (terminal and effects).
- `magentos-runner`: the agent runner behind the CLI's `runner` feature (`magentos run`): one session per enrolled agent claims a task, clones its repository through the Git proxy when it has no copy, runs its harness in a Git worktree without a Magentos token, keeps the lease while the session is active, runs the checks of the repository's `.magentos.toml`, then pushes and proposes or releases. A front end on `magentos-client`.
- `magentos-mcp`: MCP adapter (stdio and Streamable HTTP) that lets coding agents claim, renew, and propose tasks. A thin layer over `magentos-client` with the agent's own token: every rule stays in the API.
- `magentos-shell`: the web shell's server (opt-in, see `docs/SHELL.md`): each console WebSocket gets `bash` in a terminal with the CLI, under the caller's token, only when `GET /v1/me` lists `io.magentos.shell.use`. A front end like the MCP adapter: it holds no credentials and every rule stays in the API.

### Outside `crates/`

- `xtask`: `cargo xtask check`, the architecture test that holds the crate layering above, and `cargo xtask docs`, which extracts the architecture from the working tree on demand. Its prose is in `docs/architecture/annotations.toml`; nothing it produces is committed.
- `web`: browser console (React, TypeScript, Vite, shadcn/ui) that `magentos-api` serves with its `console` feature. It renders and asks; rules stay in the crates. `web/src/gen` is generated by `cargo test` (ts-rs types, ops catalog): never edit it, commit it after changing a contract.
- `migrations`: PostgreSQL schema migrations of the control plane; `migrations/identity` holds the identity service's. `magentos_storage::MIGRATOR` and `magentos_identity::MIGRATOR` embed them: services run them at startup, and tests take `#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]`.
- `docs`: local-development, API, and contributor documentation; `docs/adr` records the architectural decisions, and `GLOSSARY.md` at the root names the domain's terms.

Keep application rules out of HTTP handlers, CLI commands, and future MCP/Web UI adapters. Put reusable validation in contracts, state transitions in domain code, and database behavior in storage.

## Engineering rules

- Use typed IDs and structured errors at module boundaries.
- Keep every identifier in the `io.magentos` namespace: resource names are `mrn:io.magentos:<resource>:<uuid>`, event types `io.magentos.<aggregate>.<event>.v<n>`, outbox destinations and labels `io.magentos.<name>`.
- Require idempotency keys for mutation endpoints and persist/replay their durable outcomes.
- Use PostgreSQL transactions for state transitions, leases, evidence acceptance, and accepted-ref changes.
- Keep model calls, Git commands, artifact uploads, and validation execution outside database transactions.
- Open every writing transaction with `Store::begin_change` so the change log can attribute it (reads that need a transaction use `Store::begin_read`), and give every new state table a `record_change` trigger that strips secret columns.
- Give every lint suppression a reason, and prefer `#[expect(lint, reason = "...")]` to `#[allow]`.
- Keep everything working on Windows, macOS, and Linux: build paths with `Path`/`path.join` rather than hard-coded separators, do not depend on file-system case sensitivity, and prefer `cargo xtask` or Rust/Node tooling to scripts tied to one shell.
- Treat runners as untrusted. Do not grant them repository-wide or protected-ref credentials.
- Add focused tests for new validation, state-machine, idempotency, recovery, or concurrency behavior.

## Validation

Run before committing:

```bash
cargo xtask check
```

It runs fmt, clippy, the architecture test, and the workspace tests, each once with every opt-in feature on, then `docker compose config --quiet` and, when `web/` changed on the branch, `npm run lint`, `typecheck`, `test`, and `build`. The tests need `DATABASE_URL`. Without PostgreSQL, run `cargo xtask check --no-test` and say that the tests did not run.

A review step runs first. It fails when a test is weakened (an assertion or test removed without one added back, `#[ignore]`, `.skip`, `.only`) and lists the paths a human must read (migrations, identity, secrets, policy, workflows, lockfiles). Never pass `--allow-weakened-tests` on your own: report the files and let the user decide.

Each step prints only its warnings, errors, failed tests, and panics, with the six lines after each (at most 100 lines a step); `--verbose` prints everything. When the excerpt is not enough, run the failing step on its own rather than the whole check with `--verbose`.

Many rules above are enforced by checks, hooks, or the schema. [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md) lists which. When a check refuses your change, fix the cause rather than suppressing the check. For changes that cross crates, follow the project skills: `add-contract-field`, `add-state-table`, and `add-mutation-route`.

## Definition of done

"Done" means it works, not that it compiles. Typecheck and lint prove the code is well formed; only a run proves a flow.

- For a change visible in the console, start the app (the `run` skill) and walk the flow end to end before saying it is done. For a flow that has no test yet, add one: `web/src/features/setup/SetupPage.test.tsx` is the model (a `// @vitest-environment jsdom` screen test against a fake API that keeps state, with a slow list so stale data shows).
- Report every check that failed or did not run at the top of the report, before any "done". Never write "done" above a failing, skipped, or unrun check.
- When fixing one screen, search for the others that do the same thing and fix or align them (the Connections page and the setup wizard diverged once).
- Run `web/` tests from PowerShell, not Git Bash: from a `/c/...` path vitest loads twice and every file fails at load with `Cannot read properties of undefined (reading 'config')`.

## Commit messages

Do not create a commit unless the user explicitly requests one. Do not add a `Co-authored-by` trailer unless the user explicitly requests it.

Always pass the message with `-m`, including when concluding a merge. Never use `git commit --no-edit`: it keeps the `#` comment lines of Git's message template in the commit message.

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
