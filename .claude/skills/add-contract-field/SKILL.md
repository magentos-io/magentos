---
name: add-contract-field
description: Add, rename, or remove a field in a Magentos API request or response, end to end (contracts, storage and migration, API, client, CLI, MCP, TUI, web, docs). Use whenever a type in crates/core/magentos-contracts changes shape, even for one optional field.
---

# Add a field to an API contract

A contract type is shared by every crate and, through ts-rs, by the web
console. One field therefore crosses up to nine places. Work from the inside
out, so the compiler and the tests tell you what is still missing.

Reference: commit `ccbcd6e` (`max_lease_seconds` on projects) shows the full path.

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

## 2. Storage and schema, if the field is persisted

- Write a new migration: follow `.claude/skills/add-state-table` (section
  "Adding a column"). Never edit a migration already on `main`; the guard hook
  refuses it.
- Read the column in the `*Row` struct and its `TryFrom` into the response.
- Write it inside the command's `run_command` closure. The `request_hash` must
  include the new field, or a replay with a different value would be accepted.
- Test in `crates/server/magentos-storage/tests/`: validation, a replay with the same
  key, the same key with other input (`StorageError::IdempotencyKeyReused`),
  and the `change_log` row. `an_update_is_validated_replayed_and_recorded` in
  `tests/lease_cap.rs` is the model.

## 3. API: `crates/server/magentos-api`

- The handler stays thin: extract, call `validate_*`, call the store. No rule
  lives in a handler.
- Map any new `StorageError` variant in `src/error.rs`.
- Add a route test under `src/routes/tests/`.

## 4. Front ends

- `crates/front-ends/magentos-client/src/client.rs`: the typed call, with a test in
  `tests/calls.rs`.
- CLI (`crates/front-ends/magentos-cli/src/commands/…`): a flag that calls the same
  `validate_*` before sending.
- MCP (`crates/front-ends/magentos-mcp/src/tools.rs`), only if agents need the field. The
  test `the_tool_list_fits_the_token_budget` must still pass: shorten text, do
  not raise the budget.
- TUI (`crates/front-ends/magentos-tui`) and web (`web/src/features/…`), if operators see
  the field.

## 5. Generated types: `web/src/gen`

Do not edit it by hand (the guard hook refuses). Run:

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

- `cargo xtask check` passes (add `--web` if only the generated types changed web/).
- Storage tests cover validation, replay, key reuse, and the change log.
- `git status web/src/gen` shows the regenerated types staged with the change.
