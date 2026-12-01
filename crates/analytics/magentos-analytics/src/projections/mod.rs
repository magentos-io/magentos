//! The projections the service runs. Adding one is a module here and a line
//! in [`all`]; its tables go in a migration of `migrations/analytics/`.

mod attempts;
mod catalog;
mod changes;
mod erasure;

use std::sync::Arc;

use magentos_contracts::EventEnvelope;
use serde::de::DeserializeOwned;

use crate::projection::{Projection, ProjectionError};

pub use attempts::Attempts;
pub use catalog::Catalog;
pub use changes::Changes;
pub use erasure::Erasure;

/// Every projection the service runs.
pub fn all() -> Vec<Arc<dyn Projection>> {
    vec![
        Arc::new(Catalog),
        Arc::new(Attempts),
        Arc::new(Changes),
        Arc::new(Erasure),
    ]
}

/// The payload of `event`, as `T`.
fn payload<T: DeserializeOwned>(event: &EventEnvelope) -> Result<T, ProjectionError> {
    Ok(serde_json::from_value(event.data.clone())?)
}
