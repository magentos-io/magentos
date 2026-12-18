# Front ends

Touch only the ones the field reaches.

- `crates/front-ends/magentos-client/src/client.rs`: the typed call, with a test in
  `tests/it/calls.rs`.
- CLI (`crates/front-ends/magentos-cli/src/commands/…`): a flag that calls the same
  `validate_*` before sending.
- MCP (`crates/front-ends/magentos-mcp/src/tools.rs`), only if agents need the field. The
  test `the_tool_list_fits_the_token_budget` must still pass: shorten text, do
  not raise the budget.
- TUI (`crates/front-ends/magentos-tui`) and web (`web/src/features/…`), if operators see
  the field.
