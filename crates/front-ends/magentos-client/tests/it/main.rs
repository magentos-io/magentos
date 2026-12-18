//! The integration tests of the client, in one binary: one binary links
//! once, where one per file linked the crate and its dependencies again for
//! each (see docs/adr/0013-build-strategy.md).

mod calls;
mod loopback;
mod stream;
