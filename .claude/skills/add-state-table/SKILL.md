---
name: add-state-table
description: Write a PostgreSQL migration for Magentos that adds a state table or a column, with its record_change trigger, secret columns hidden, and the storage tests. Use for any new file in migrations/.
---

# Add a state table or a column

Every row change in Magentos is recorded in `change_log` by a database
trigger, so nothing can bypass the log: not a cascade, not manual SQL. A new
table without the trigger is a hole in the audit trail. The test
`every_state_table_records_its_changes` (`crates/server/magentos-storage/tests/it/change_log.rs`)
fails until the trigger exists.

## The migration file

- Name it `migrations/<next number>_<snake_case_name>.sql`, four digits, one
  more than the highest file. `sqlx::migrate!` embeds the folder at build time.
- **Never edit a migration that is on `main`.** Every database that applied it
  checks its checksum and would refuse to start. The guard hook denies the edit.
  Write a new migration that alters the schema instead.
- Open the file with a comment that says why the change exists and how it is
  used, as `0019_project_lease_cap.sql` and `0022_oauth_clients_and_device_flow.sql`
  do. Say explicitly whether a column is secret.

## A new table

```sql
CREATE TABLE things (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id),
    -- Constraints carry the rules the database can hold on its own.
    status TEXT NOT NULL CHECK (status IN ('open', 'closed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON things
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id');
```

`record_change` takes three comma-separated column lists:

1. the columns that identify the row (joined with `:` into `record_key`);
2. the UUID columns that file the change under a resource: the row's own ID
   and every parent it references, so the change shows in each history;
3. optional: the columns never copied into the log. **Every column that holds
   secret material goes here**: token hashes, ciphertext, nonces, state hashes.
   Columns that change on every poll without meaning anything (such as
   `next_poll_at`) can go here too, so the log does not grow with noise.

Examples already in the schema: `agent_tokens` hides `token_hash`,
`encrypted_secrets` hides `ciphertext,nonce,wrapped_key,wrapping_nonce`.

A bookkeeping table that is not state (an index of other data, a cursor) must
be added on purpose to `UNLOGGED_TABLES` in `tests/it/change_log.rs`, with a reason
in the review. That is rare: the default is the trigger.

## Adding a column

- Prefer `NOT NULL DEFAULT <value>` so existing rows stay valid and no running
  code breaks. Name constraints: `CONSTRAINT <table>_<column>_check CHECK (…)`.
- The table's existing `record_change` trigger already covers a new column.
  If the column is secret, recreate the trigger in the migration with the
  column in the third list (`DROP TRIGGER record_change ON …; CREATE TRIGGER …`).

## Storage code

- Every write goes through `run_command` (idempotent mutations) or
  `begin_change` directly. A multi-query read uses `begin_read`, which is
  read-only. Clippy refuses `pool.begin()` anywhere else.
- No Git command, HTTP call, or model call inside the transaction. Do that work
  before, then let the command replay on a repeat (`stored_response` saves the
  work on retries).
- Events use `io.magentos.<aggregate>.<event>.v<n>`; the database rejects any
  other name.

## Tests: `crates/server/magentos-storage/tests/it/`

Each test runs in its own migrated database
(`#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]`, or `"crate::MIGRATOR"`
inside `magentos-storage`) and needs `DATABASE_URL` (see `docs/LOCAL_DEVELOPMENT.md`).

- The schema refuses invalid rows (one test per `CHECK`), as
  `the_schema_refuses_a_cap_outside_the_range` does.
- A write lands in `change_log` with its resources, and the secret columns are
  absent from `before_state` and `after_state`.
- `every_state_table_records_its_changes` passes.

## Done when

- `cargo xtask check` passes, tests included (the trigger test needs PostgreSQL;
  if it is not available locally, say so: CI runs it).
- The migration starts with its "why" comment and names its secret columns.
