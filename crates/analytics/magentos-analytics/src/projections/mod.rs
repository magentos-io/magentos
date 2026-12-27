//! The projections the service runs. Adding one is a module here and a line
//! in [`all`]; its tables go in a migration of `migrations/analytics/`.

mod attempt_loops;
mod attempts;
mod availability;
mod catalog;
mod changes;
mod erasure;
mod flows;
mod guardrails;
mod points;
mod reports;
mod skills;
mod split_refusals;
mod verification;

use std::sync::Arc;

use magentos_contracts::EventEnvelope;
use serde::de::DeserializeOwned;

use crate::projection::{Projection, ProjectionError};

pub use attempt_loops::AttemptLoops;
pub use attempts::Attempts;
pub use availability::Availability;
pub use catalog::Catalog;
pub use changes::Changes;
pub use erasure::Erasure;
pub use flows::Flows;
pub use guardrails::Guardrails;
pub use points::Points;
pub use reports::{AGENT_SOURCE_PREFIX, Reports};
pub use skills::Skills;
pub use split_refusals::SplitRefusals;
pub use verification::Verification;

/// Every projection the service runs.
pub fn all() -> Vec<Arc<dyn Projection>> {
    vec![
        Arc::new(Catalog),
        Arc::new(Attempts),
        Arc::new(Changes),
        Arc::new(Reports),
        Arc::new(Points),
        Arc::new(Availability),
        Arc::new(Skills),
        Arc::new(Guardrails),
        Arc::new(Verification),
        Arc::new(Flows),
        Arc::new(SplitRefusals),
        Arc::new(AttemptLoops),
        // Last: it erases what the others wrote for the same event.
        Arc::new(Erasure),
    ]
}

/// The payload of `event`, as `T`.
fn payload<T: DeserializeOwned>(event: &EventEnvelope) -> Result<T, ProjectionError> {
    Ok(serde_json::from_value(event.data.clone())?)
}
