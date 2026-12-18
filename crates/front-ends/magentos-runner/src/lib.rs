//! The runner behind `magentos run`: it starts coding-agent harnesses in Git
//! worktrees and keeps the Magentos protocol for them.
//!
//! A model only reads, codes, tests, and commits. The runner claims a task
//! with the agent's token, renews the lease while the session shows activity,
//! runs the local checks, pushes the branch, and proposes the change, or
//! releases the task when the harness dies, idles, or runs out of time. The
//! harness never receives a Magentos token.
//!
//! It talks to Magentos only through [`magentos_client`] and never touches the
//! database.

pub mod activity;
pub mod agents;
pub mod build;
pub mod cache;
pub mod checks;
pub mod config;
pub mod courier;
pub mod discussion;
pub mod egress;
pub mod events;
pub mod executor;
pub mod git;
pub mod harness;
pub mod host;
pub mod instructions;
pub mod kit;
pub mod lease;
pub mod live;
pub mod load;
pub mod messages;
pub mod planning;
pub mod presets;
pub mod process;
pub mod prompt;
pub mod retry;
pub mod secrets;
pub mod session;
pub mod signals;
pub mod skills;
pub mod supervisor;
pub mod telemetry;
pub mod tools;
pub mod usage;
pub mod verification;
