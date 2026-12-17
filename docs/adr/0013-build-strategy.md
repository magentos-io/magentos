# One test binary per crate, one feature set per run, line tables only

A cold `cargo test --workspace --no-run` took 135 s (684 CPU-seconds on ten
cores), and `cargo xtask check` compiled the dependencies up to three times.
The time went to three places, each measured with `cargo build --timings`:

- **79 integration test binaries.** Each file directly in a crate's `tests/`
  is a binary that links the crate and its dependencies again, and compiles
  `tests/common` again. They took 345 CPU-seconds, more than every workspace
  library together (172), and kept the cores busy while `magentos-api`, the
  longest crate, waited for one.
- **A feature set per run.** Cargo resolves the dependencies' features once
  per invocation. After a `--workspace` build, `--package magentos-api
  --features console` compiled 110 dependency crates again (37 s), and
  `--package magentos-cli --features tui,runner` 115.
- **Full debug info**, the default, in codegen and linking.

## Decision

- A crate's integration tests are modules of **`tests/it/main.rs`**: one
  binary per crate. `xtask/tests/architecture.rs` refuses a second one.
  `magentos-mcp` keeps two, `stdio` and `http`, which run one suite over each
  transport through `crate::TRANSPORT`.
- **`cargo xtask check` and CI run clippy and the tests once**, over the
  workspace with every opt-in feature on (`ALL_FEATURES` in
  `xtask/src/main.rs`). A CI job, *Default features*, checks that
  `magentos-cli` and `magentos-api` still build without them.
- **`[profile.dev] debug = "line-tables-only"`**, and no debug info for
  dependencies. Backtraces keep file and line; `CARGO_PROFILE_DEV_DEBUG=full`
  brings variables back for a debugger.

Together they take the cold build to 93 s (464 CPU-seconds), and an edit of
`magentos-contracts` from 34 s to 26 s.

## Alternatives rejected

- **A `cargo-hakari` workspace-hack crate**, which pins one feature set for
  every invocation and would have kept the per-feature runs. It adds a
  generated crate, a tool, and a CI check that it is regenerated, to save what
  one unified run saves with neither.
- **Splitting `magentos-api`.** Alone, its library builds in 11 s; the 30 s it
  took in a cold build was waiting for a core, which the first decision frees.

## Consequences

- A new test file goes in `tests/it/` with a `mod` line in `main.rs`; a test
  run is filtered by name (`cargo test -p magentos-storage --test it tasks::`).
- Locally, nothing checks the packages without their opt-in features: a
  `cfg(feature)` breakage there shows only in CI's *Default features* job.
