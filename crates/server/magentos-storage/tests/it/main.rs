//! The integration tests of the storage, in one binary: one binary links
//! once, where one per file linked the crate and its dependencies again for
//! each (see docs/adr/0013-build-strategy.md).

mod common;

mod access;
mod accounts;
mod agents;
mod attempts;
mod authorization;
mod catalog;
mod change_log;
mod changes;
mod commands;
mod credentials;
mod dependencies;
mod environments;
mod governance;
mod groups;
mod guardrails;
mod instructions;
mod integration;
mod interventions;
mod kits;
mod lease_cap;
mod lease_endings;
mod loops;
mod oauth_device;
mod outbox;
mod roles;
mod runner_hosts;
mod secrets;
mod skills;
mod tags;
mod task_next;
mod tasks;
mod tenants;
mod verification;
