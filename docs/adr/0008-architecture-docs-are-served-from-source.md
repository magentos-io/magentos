# Architecture documentation is served from the source

The architecture of Magentos is drawn from the code when someone asks for it,
by `cargo xtask docs serve`, and is not kept as diagrams in the repository.
Crates, layers, and dependencies come from Cargo, services and databases from
`compose.yaml`, event types and the stream from the source, routes from the
router files. The only prose is `docs/architecture/annotations.toml`, which says
what each part is for.

The code changes faster than a diagram is redrawn, and a committed rendering
needs a drift check that fails a branch for a reason unrelated to its change. A
note that is missing or out of date is a warning in the explorer instead, and
fails nothing.

The cost: it needs a checkout and a toolchain (`docs build` writes one file for
someone without), it shows what the code states and not what runs, and what the
extractors cannot see, such as an event type built with `format!`, is absent.
