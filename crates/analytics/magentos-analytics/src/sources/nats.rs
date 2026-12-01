//! The control plane's events, live from NATS JetStream.
//!
//! A durable consumer reads every `io.magentos.>` event, from the start of the
//! stream on its first run. Each message is acknowledged only once applied,
//! refused for good when it can never be, and redelivered after a database
//! failure. Only services publish to the stream, so its events are observed.

use std::time::Duration;

use async_nats::jetstream::{self, AckKind, consumer::pull};
use futures_util::StreamExt;
use magentos_contracts::{EVENT_SUBJECTS, EventEnvelope, Trust};
use tokio::sync::watch;

use crate::{
    config::EventSettings,
    pipeline::{Applied, Pipeline},
};

/// How long to wait before reconnecting after the stream failed, and before
/// a message whose database write failed is redelivered.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// How long a delivered message may stay unacknowledged before redelivery.
const ACK_WAIT: Duration = Duration::from_secs(30);
/// The `source` recorded for messages that are not CloudEvents.
const UNREADABLE_SOURCE: &str = "nats";

/// What to tell the stream about one message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement {
    /// Applied, already applied, or dead-lettered: done with it.
    Ack,
    /// Not applied now: deliver it again later.
    Retry,
}

/// Applies one message's payload and says how to settle it. `delivery`
/// names the message by its subject and place in the stream, so one that is
/// not a CloudEvent is kept once however often it is delivered.
pub async fn settle(pipeline: &Pipeline, delivery: &str, payload: &[u8]) -> Settlement {
    let event: EventEnvelope = match serde_json::from_slice(payload) {
        Ok(event) => event,
        Err(error) => {
            let id = delivery;
            let reason = format!("not a CloudEvent: {error}");
            return match pipeline
                .dead_letter_message(UNREADABLE_SOURCE, id, &reason, payload)
                .await
            {
                Ok(()) => Settlement::Ack,
                Err(_) => Settlement::Retry,
            };
        }
    };
    match pipeline.apply(event, Trust::Observed).await {
        Ok(Applied::New | Applied::Repeat | Applied::DeadLettered) => Settlement::Ack,
        Err(error) => {
            tracing::warn!(%error, "applying an event failed; it will be redelivered");
            Settlement::Retry
        }
    }
}

/// Consumes events until `shutdown` turns `true`, reconnecting after a
/// failure. The service keeps answering queries while the bus is away.
pub async fn consume(
    pipeline: Pipeline,
    settings: EventSettings,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            result = consume_once(&pipeline, &settings) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "reading events failed; retrying");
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

async fn consume_once(
    pipeline: &Pipeline,
    settings: &EventSettings,
) -> Result<(), async_nats::Error> {
    let client = async_nats::connect(&settings.url).await?;
    let stream = jetstream::new(client).get_stream(&settings.stream).await?;
    let consumer = stream
        .get_or_create_consumer(
            &settings.consumer,
            pull::Config {
                durable_name: Some(settings.consumer.clone()),
                filter_subject: EVENT_SUBJECTS.to_owned(),
                deliver_policy: jetstream::consumer::DeliverPolicy::All,
                ack_wait: ACK_WAIT,
                ..Default::default()
            },
        )
        .await?;
    tracing::info!(stream = %settings.stream, "reading events");
    let mut messages = consumer.messages().await?;
    while let Some(message) = messages.next().await {
        let message = message?;
        let place = message.info().map_or_else(
            |_| uuid::Uuid::new_v4().to_string(),
            |info| format!("{}/{}", info.stream, info.stream_sequence),
        );
        let delivery = format!("{}:{place}", message.subject);
        match settle(pipeline, &delivery, &message.payload).await {
            Settlement::Ack => message.ack().await?,
            Settlement::Retry => message.ack_with(AckKind::Nak(Some(RETRY_DELAY))).await?,
        }
    }
    Ok(())
}
