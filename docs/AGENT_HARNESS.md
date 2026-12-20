# Working on Magentos with coding agents

Most of Magentos is written with coding agents. This page describes what keeps
their output trustworthy, so that a human reviews behaviour rather than
re-checking the same rules on every change.

Each rule lives in the most reliable layer that can hold it, in this order:

1. **The code itself.** An API that makes the wrong choice impossible, such as
   `Store::begin_change` and `Store::begin_read`.
2. **Deterministic checks.** The compiler, lints, the architecture test, the
   database tests. They run the same way for every author.
3. **Hooks.** Claude Code runs them, so an agent cannot skip them.
4. **Skills and `AGENTS.md`.** Prose, for what needs judgment.

When an agent gets something wrong, move the fix as high in that list as it
will go. Adding a line to `AGENTS.md` is the last resort, not the default.

## One command: `cargo xtask check`

```bash
cargo xtask check             # everything AGENTS.md asks before a commit
cargo xtask check --no-test   # without the tests that need PostgreSQL
cargo xtask check --web       # also check web/ when this branch did not change it
cargo xtask check --verbose   # print each step's full output
cargo xtask check --allow-weakened-tests   # accept what the review step flags, once a human has read it
```

`cargo xtask docs serve` is not a check: it draws the architecture from the
working tree (see [ARCHITECTURE.md](ARCHITECTURE.md)).

Each step prints only its warnings, errors, failed tests, and panics, each
with the six lines after it, where the file and line sit, and at most 100
lines a step. A coding agent reads every line it is shown and resends it on
each later turn, so a full build log would cost it more than the fix. When
the excerpt is not enough, run the failing step on its own.

It runs, in CI's order and stopping at the first failure: `cargo fmt --check`,
clippy, the architecture test, and the workspace tests (they need
`DATABASE_URL`, see [local development](LOCAL_DEVELOPMENT.md)), each in one
run with every opt-in feature on (`tui`, `runner`, `console`) so that the
dependencies compile once ([ADR 0013](adr/0013-build-strategy.md)), `docker compose config --quiet`
when Docker is installed, and the web console's lint, typecheck, test, and
build when `web/` changed on the branch. It also reports when `web/src/gen`
needs committing.

On Windows, a running executable cannot be replaced. If an MCP client is
running `target/debug/magentos-mcp.exe`, as a Claude Code session configured
with the Magentos tools does, the tests fail with `failed to remove file …
magentos-mcp.exe`. Give the check its own build directory:
`CARGO_TARGET_DIR=target/check cargo xtask check`.

## What the checks enforce

| Rule | Enforced by |
|---|---|
| Writing transactions start with `Store::begin_change` | `clippy.toml` (`disallowed-methods` on `Pool::begin` and `begin` on connections); reads use `Store::begin_read`, which PostgreSQL keeps read-only |
| Every state table has a `record_change` trigger | `every_state_table_records_its_changes` in `crates/server/magentos-storage/tests/it/change_log.rs` |
| Event types are in the `io.magentos` namespace | a database constraint (migration `0015`) |
| Front ends never touch the database | `xtask/tests/architecture.rs` |
| Contracts and domain rules do no I/O | `xtask/tests/architecture.rs` |
| Only the server crates use `sqlx`; nothing depends on `magentos-api` | `xtask/tests/architecture.rs` |
| Every crate is in a layer (the lists are in `xtask/src/layers.rs`) and inherits the workspace lints | `xtask/tests/architecture.rs` |
| Every crate sits in its layer's folder, `crates/<layer>/<package>/` | `xtask/tests/architecture.rs` |
| Manifests take workspace crates from `[workspace.dependencies]`, never by `path` | `xtask/tests/architecture.rs` |
| A crate links one integration test binary: its tests are modules of `tests/it/main.rs` (`magentos-mcp` excepted, one per transport) | `xtask/tests/architecture.rs` |
| A lint suppression says why | `clippy::allow_attributes_without_reason` in `[workspace.lints]` |
| No `unsafe`, `dbg!`, `todo!`, or `unimplemented!` | `[workspace.lints]` |
| `web/src/gen` matches the Rust contracts | CI's drift check |
| No test is weakened: an assertion or test removed from a file without one added back, `#[ignore]`, `.skip`, `.only`, `.todo` | the review step of `cargo xtask check` (`xtask/src/review.rs`); fails unless `--allow-weakened-tests` |
| A human reads schema, credentials, secrets, policy, workflows, and dependency locks | the same step lists them by path; it never fails on them |

The review step runs first, compares the working tree with where the branch
left main, and always prints one explicit line per question: "no test weakened"
or the files, "nothing sensitive touched" or the paths. It reads lines, so it
sees a removed or disabled check but not a changed expected value, and a test
moved to another file shows as removed. Read what it lists; do not accept it
by reflex.

Prefer `#[expect(lint, reason = "...")]` to `#[allow]`: it fails once the
exception is no longer needed, so stale suppressions cannot pile up.

## Claude Code hooks

`.claude/settings.json` declares them, and the scripts are in `.claude/hooks/`.
They need Node.js on the `PATH`.

**Guard** (`guard.mjs`, before each edit or shell command):

- *Refuses* edits to `web/src/gen` (generated by `cargo test`) and to migrations
  already on `main` (sqlx would refuse every database that applied them). The
  refusal tells the agent what to do instead.
- *Refuses* `git commit --no-edit`, which keeps the `#` lines of Git's message
  template in the message. The agent passes the message with `-m` instead.
- *Asks the developer* before an edit to the verification layer: `clippy.toml`,
  the lint sections of any `Cargo.toml`, `.cargo/config.toml`, `.github/`,
  `.claude/settings.json` and `.claude/hooks/`, `xtask/`, and the web
  console's `biome.json`, `tsconfig*.json`, and `vite.config.ts`.
- *Asks the developer* before an edit adds a suppression: `#[allow]`,
  `#[expect]`, `#[ignore]`, `eslint-disable` or `biome-ignore`, `@ts-ignore`,
  or a skipped test.
- For shell commands it is a heuristic: a command that looks like it writes to
  one of those paths asks first.

**Stop checks** (`stop-checks.mjs`, when the agent ends its turn): checks only
the files changed during the session, so your own pending work is not blamed
on the agent. Rust changes run `cargo fmt --check` and clippy on the touched
crates, with the `tui`, `runner`, or `console` feature when relevant. `web/` changes run
the web console's lint and typecheck. On failure the agent receives the error
and keeps working. After three refusals in a row it may stop, with a warning.
Tests are left to `cargo xtask check` and CI. Set `MAGENTOS_SKIP_STOP_CHECKS=1`
to turn the stop checks off for a session.

## Skills

Project skills in `.claude/skills/` are procedures for the changes that cross
several crates, where a missed step is easy:

| Skill | When |
|---|---|
| `add-contract-field` | A request or response type changes shape |
| `add-state-table` | A new migration: a table or a column |
| `add-mutation-route` | A new or changed POST, PUT, PATCH, or DELETE endpoint |

A skill points to checks and commands rather than repeating rules. When a skill
fails to prevent a mistake, first look for a check that would catch it, then
update the skill.

`/learn` applies that rule at the end of a session. It lists what the session
got wrong or was corrected on, places each lesson in the highest layer above
that can hold it (a check, a hook, a skill, `AGENTS.md` or `docs/`, or the
agent's memory outside the repository), and proposes each change as a diff.
Nothing in the repository changes until the developer accepts it, and the
skill never keeps a log of mistakes. Only the developer starts it: the agent
does not load it by itself.
