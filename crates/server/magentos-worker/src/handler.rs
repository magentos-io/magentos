//! The work done for one kind of event.

use std::time::Duration;

use async_trait::async_trait;
use magentos_storage::OutboxDelivery;
use thiserror::Error;

/// Performs what one event type asks of the worker's destination.
///
/// Delivery is at least once and in no guaranteed order: a handler may see an
/// event again after a crash or a lapsed claim, and may see a later event of
/// the same aggregate first. A handler must therefore be idempotent. It
/// derives the idempotency keys of its mutations from
/// [`OutboxDelivery::id`], which stays the same across redeliveries, and
/// reconciles with the outside world before acting again.
///
/// Like every other caller, a handler never holds a database transaction open
/// across a network call. Its storage writes are attributed to the worker.
#[async_trait]
pub trait Handler: Send + Sync {
    /// Versioned event type served, such as `io.magentos.change.proposed.v1`.
    fn event_type(&self) -> &'static str;

    /// Handles one delivery.
    ///
    /// It must finish within the worker's visibility timeout; one that runs
    /// longer is abandoned and its delivery retried.
    async fn handle(&self, delivery: &OutboxDelivery) -> Result<(), HandlerError>;
}

/// Why a handler could not complete a delivery.
#[derive(Debug, Error)]
pub enum HandlerError {
    /// A failure that may pass, such as an unreachable host. The delivery is
    /// retried with backoff and dead-lettered once its attempts run out.
    #[error("{0}")]
    Retryable(String),
    /// A failure that retrying cannot fix, such as a payload that does not
    /// decode. The delivery is dead-lettered at once.
    #[error("{0}")]
    Permanent(String),
    /// Nothing failed, but what the delivery waits for outside has not
    /// happened yet, such as checks still running. The delivery is handled
    /// again after the delay, and waiting does not use up its attempts.
    #[error("waiting: {reason}")]
    NotYet { after: Duration, reason: String },
}
