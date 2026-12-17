# Storage and schema, when the field is persisted

- Write a new migration: follow `.claude/skills/add-state-table` (section
  "Adding a column"). Never edit a migration already on `main`; the guard hook
  refuses it.
- Read the column in the `*Row` struct and its `TryFrom` into the response.
- Write it inside the command's `run_command` closure. The `request_hash` must
  include the new field, or a replay with a different value would be accepted.
- Test in `crates/server/magentos-storage/tests/it/` (a new file is a module of its `main.rs`): validation, a replay with the same
  key, the same key with other input (`StorageError::IdempotencyKeyReused`),
  and the `change_log` row. `an_update_is_validated_replayed_and_recorded` in
  `tests/it/lease_cap.rs` is the model.
