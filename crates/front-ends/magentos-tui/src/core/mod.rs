//! The console without a terminal: what it knows, wants, and does.
//!
//! Nothing here draws or reads keys, so the same core can back another front
//! end. [`app::App::update`] is the only place state changes; it returns the
//! I/O to perform as [`app::Effect`]s instead of performing it.

pub mod action;
pub mod app;
pub mod attention;
pub mod catalog;
pub mod connect;
pub mod cursor;
pub mod diff;
pub mod filter;
#[cfg(test)]
pub(crate) mod fixtures;
pub mod graph;
pub mod live;
pub mod palette;
pub mod query;
pub mod store;
pub mod sync;
pub mod timeline;
