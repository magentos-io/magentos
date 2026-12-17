//! The integration tests of the analytics, in one binary: one binary links
//! once, where one per file linked the crate and its dependencies again for
//! each (see docs/adr/0013-build-strategy.md).

mod common;

mod alerts;
mod availability;
mod backfill;
mod bi;
mod defined;
mod estimates;
mod exports;
mod guardrails;
mod http;
mod live;
mod nats;
mod otlp;
mod pipeline;
mod pricing;
mod projections;
mod query;
mod reports;
mod rollups;
mod skills;
