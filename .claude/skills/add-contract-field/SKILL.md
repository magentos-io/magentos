---
name: add-contract-field
description: Add, rename, or remove a field in a Magentos API request or response, end to end (contracts, storage and migration, API, client, CLI, MCP, TUI, web, docs). Use whenever a type in crates/core/magentos-contracts changes shape, even for one optional field.
model: sonnet
---

# Add a field to an API contract

A contract type is shared by every crate and, through ts-rs, by the web
console. One field therefore crosses up to nine places. Work from the inside
out, so the compiler and the tests tell you what is still missing.

Reference: commit `ccbcd6e` (`max_lease_seconds` on projects) shows the full path.
Read it with `git show --stat ccbcd6e`, not the whole diff.

## 0. Scope first

Before editing, list which of sections 2 to 6 apply and skip the others: no
storage if the field is not persisted, no MCP unless agents need it, no TUI or
web unless operators see it. Open a front-end file only for a place on that
list. Do not spawn subagents: the edits are small and the compiler guides them.

## 1. Contract: `crates/core/magentos-contracts`

- Add the field to the request or response struct. Requests keep
  `#[serde(deny_unknown_fields)]`.
- An optional field on a request uses
  `#[serde(default, skip_serializing_if = "Option::is_none")]`. A new field on a
  response is additive: old clients ignore it.
- Use a typed ID (`ProjectId`, `TaskId`…) or a dedicated type, never a bare
  `Uuid` or a free `String` for something with rules.
- Put the rule in a `validate_*` function next to the type, for example
  `validate_max_lease_seconds`. The API, the CLI, and storage all call that
  function, never a copy of it. Add unit tests for both edges of the rule.
- Write a doc comment that says what the field means for the caller and when
  it applies, not how it is implemented.

## 2. Storage, only if the field is persisted

Read `storage.md` in this folder (migration, row, `request_hash`, tests), and
nothing else about storage.

## 3. API: `crates/server/magentos-api`

- The handler stays thin: extract, call `validate_*`, call the store. No rule
  lives in a handler.
- Map any new `StorageError` variant in `src/error.rs`.
- Add a route test under `src/routes/tests/`.

## 4. Front ends

Read `front-ends.md` in this folder (client, CLI, MCP, TUI, web), and touch
only the ones the field reaches.

## 5. Generated types: `web/src/gen`

Do not edit it by hand (the guard hook refuses). Run it once, after the
contract is final, not after each edit:

```bash
cargo test -p magentos-contracts -p magentos-ops
```

Then commit the files it rewrote, together with the contract change. CI fails
when they drift.

## 6. Docs

Update `docs/API.md` (the endpoint's section and its example JSON). Update
`docs/MCP.md` if an agent tool changed and `docs/WEB.md` or `docs/TUI.md` if a
screen changed.

## Done when

- While working, check one crate at a time (`cargo test -p <crate>`,
  `cargo clippy -p <crate>`). Run `cargo xtask check` once, at the end, not
  after each step. Add `--web` if only the generated types changed web/.
- Storage tests cover validation, replay, key reuse, and the change log.
- `git status web/src/gen` shows the regenerated types staged with the change.
