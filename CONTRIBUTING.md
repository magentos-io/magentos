# Contributing

## Architecture rules

- Keep domain rules out of HTTP handlers, MCP tools, CLI commands, and UI components.
- Make every state-changing API command idempotent and audit-ready.
- Use PostgreSQL transactions for leases, state transitions, and accepted-ref changes.
- Keep long-running model calls, Git operations, uploads, and validation outside database transactions.
- Treat runners as untrusted executors. Do not grant them repository-wide or protected-ref credentials.

## Rust workspace

| Crate | Responsibility |
|---|---|
| `magentos-contracts` | Versioned shared request, response, identifier, and validation types |
| `magentos-domain` | State-machine rules and domain invariants |
| `magentos-storage` | PostgreSQL persistence and transactional operations |
| `magentos-api` | Axum HTTP server, organized as `routes/v1/{resource}/{operation}.rs` |
| `magentos-cli` | Command-line client, organized as `commands/{resource}/{operation}.rs`; `--api-version` selects endpoint version |

## Before opening a pull request

```bash
cargo xtask check
```

It runs fmt, clippy (with the `tui` and `console` features), the architecture
test, the workspace tests, `docker compose config`, and the web console's checks
when `web/` changed. [Working with coding agents](docs/AGENT_HARNESS.md) lists
what it enforces, along with the Claude Code hooks and skills of this repository.

Every commit in a pull request follows Conventional Commits (`feat(scope): summary`); releases are cut automatically from them. See [docs/CI_AND_RELEASES.md](docs/CI_AND_RELEASES.md).

Add focused tests for new state transitions, validation rules, failure recovery, or concurrency behavior. Do not add mocks in place of PostgreSQL/Git integration tests when the behavior being tested depends on their real semantics.
