//! The crate layering AGENTS.md describes, in one place.
//!
//! `xtask/tests/architecture.rs` enforces the dependency rules between these
//! layers, and `cargo xtask docs` draws them, so both read these lists.

/// Every workspace crate, by layer. A new crate must be placed here, and in
/// its layer's folder (see `LAYERS`).
pub const FRONT_ENDS: [&str; 7] = [
    "magentos-cli",
    "magentos-client",
    "magentos-mcp",
    "magentos-ops",
    "magentos-runner",
    "magentos-shell",
    "magentos-tui",
];
pub const CORE: [&str; 3] = ["magentos-contracts", "magentos-crypto", "magentos-domain"];
pub const SERVER: [&str; 4] = [
    "magentos-api",
    "magentos-providers",
    "magentos-storage",
    "magentos-worker",
];
/// The identity service, which owns its own database, and the library every
/// other service uses to trust the tokens it issues.
pub const IDENTITY: [&str; 2] = ["magentos-auth-token", "magentos-identity"];
/// The analytics service, which owns its own database and learns from events
/// (docs/adr/0001), and the client other services call it with.
pub const ANALYTICS: [&str; 2] = ["magentos-analytics", "magentos-analytics-client"];
pub const TOOLING: [&str; 1] = ["xtask"];

/// Each layer with the folder, relative to the workspace root, that holds its
/// crates, each in a folder named after its package, so the tree shows the
/// layering these tests hold.
pub const LAYERS: [(&str, &[&str]); 6] = [
    ("crates/front-ends", &FRONT_ENDS),
    ("crates/core", &CORE),
    ("crates/server", &SERVER),
    ("crates/identity", &IDENTITY),
    ("crates/analytics", &ANALYTICS),
    ("", &TOOLING),
];
