//! Where events come from. Each source only reads and authenticates; the
//! [`Pipeline`](crate::pipeline::Pipeline) does the rest, the same for all.

pub mod backfill;
pub mod nats;
