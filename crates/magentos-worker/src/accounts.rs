//! What the control plane learns from the identity service: its accounts,
//! the users that own projects and connections.
//!
//! A durable JetStream consumer, shared by every worker of the deployment,
//! reads the `io.magentos.account.*` events from the stream both services
//! publish to. Each is applied once, in one transaction with the record of
//! its id, and acknowledged after that transaction commits. One event at a
//! time is in flight, so an account's events are applied in order whichever
//! worker takes them.

use std::time::Duration;

use async_nats::jetstream::{self, AckKind, consumer::pull};
use futures_util::StreamExt;
use magentos_contracts::EventEnvelope;
use magentos_storage::{StorageError, Store};
use tokio::sync::watch;

use crate::EventBusSettings;

/// Name of the control plane's durable consumer of account events.
pub const ACCOUNT_CONSUMER_NAME: &str = "magentos-control-plane-accounts";
/// The subjects it reads.
pub const ACCOUNT_SUBJECTS: &str = "io.magentos.account.>";
/// How long to wait before reconnecting, or before redelivering an event the
/// database could not apply.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// How long a delivered event may stay unacknowledged before redelivery.
const ACK_WAIT: Duration = Duration::from_secs(30);

/// Applies account events until `shutdown` turns `true`, reconnecting after
/// a failure. Users stay as they were while the bus is away.
pub async fn consume_accounts(
    store: Store,
    bus: EventBusSettings,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            result = consume_until_failure(&store, &bus) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "reading account events failed; retrying");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
        tokio::select! {
            () = tokio::time::sleep(RETRY_DELAY) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}

async fn consume_until_failure(
    store: &Store,
    bus: &EventBusSettings,
) -> Result<(), async_nats::Error> {
    let client = async_nats::connect(bus.url.as_str()).await?;
    let stream = jetstream::new(client).get_stream(&bus.stream).await?;
    let consumer = stream
        .get_or_create_consumer(
            ACCOUNT_CONSUMER_NAME,
            pull::Config {
                durable_name: Some(ACCOUNT_CONSUMER_NAME.to_owned()),
                filter_subject: ACCOUNT_SUBJECTS.to_owned(),
                ack_wait: ACK_WAIT,
                max_ack_pending: 1,
                ..Default::default()
            },
        )
        .await?;
    tracing::info!(stream = %bus.stream, "reading account events");
    let mut messages = consumer.messages().await?;
    while let Some(message) = messages.next().await {
        let message = message?;
        let event: EventEnvelope = match serde_json::from_slice(&message.payload) {
            Ok(event) => event,
            Err(error) => {
                tracing::error!(%error, subject = %message.subject, "skipping an event that is not a CloudEvent");
                message.ack_with(AckKind::Term).await?;
                continue;
            }
        };
        match store.apply_account_event(&event).await {
            Ok(_) => message.ack().await?,
            Err(StorageError::InvalidEvent(error)) => {
                tracing::error!(%error, id = %event.id, event_type = %event.event_type, "skipping an account event whose payload is not valid");
                message.ack_with(AckKind::Term).await?;
            }
            Err(error) => {
                tracing::warn!(%error, id = %event.id, "applying an account event failed; it will be redelivered");
                message.ack_with(AckKind::Nak(Some(RETRY_DELAY))).await?;
            }
        }
    }
    Ok(())
}
