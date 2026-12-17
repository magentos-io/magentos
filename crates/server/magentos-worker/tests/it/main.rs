//! The integration tests of the worker, in one binary: one binary links
//! once, where one per file linked the crate and its dependencies again for
//! each (see docs/adr/0013-build-strategy.md).

/// The storage tests' fixtures, which the planner's tests build on.
#[path = "../../../magentos-storage/tests/it/common/mod.rs"]
#[allow(
    dead_code,
    reason = "the worker's tests use part of the storage fixtures"
)]
mod common;

mod placement;
mod worker;
