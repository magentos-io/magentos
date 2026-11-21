//! Terminal console for Magentos operators: `magentos tui`.
//!
//! Three layers, each depending only on the one below:
//!
//! - [`core`] holds the state and decides everything, without a terminal.
//! - `ui` draws the state and maps keys to [`core::action::Action`]s.
//! - `runtime` owns the terminal, runs the core's effects on tokio, and feeds
//!   their results back as messages.

pub mod core;
mod runtime;
pub mod ui;

pub use runtime::{TuiError, run};
