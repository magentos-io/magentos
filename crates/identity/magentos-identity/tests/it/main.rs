//! The integration tests of the identity service, in one binary: one binary links
//! once, where one per file linked the crate and its dependencies again for
//! each (see docs/adr/0013-build-strategy.md).

mod accounts;
mod consumer;
mod exchange;
mod keys;
mod sign_in;
