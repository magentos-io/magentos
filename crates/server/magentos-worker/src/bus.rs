//! Publishing every event to the event bus, NATS JetStream.
//!
//! Every event is queued for [`OutboxDestination::EventBus`] when it is
//! recorded. A worker built by [`event_bus_worker`] claims those rows whatever
//! their type and publishes each one as an [`EventEnvelope`] on the subject
//! named by its type, into one stream that holds every `io.magentos.>` subject.
//!
//! The message id is the event's position in the history, so JetStream drops
//! a redelivered event within its duplicate window. Past the window, a
//! consumer still sees an event at least once: it applies each envelope `id`
//! once.
//!
//! The bus is optional. Without `MAGENTOS_NATS_URL`, no worker publishes, and
//! the rows wait in the outbox until one does.

use std::time::Duration;

use async_nats::jetstream::{self, message::PublishMessage, stream};
use async_trait::async_trait;
use magentos_contracts::{EVENT_SUBJECTS, EventEnvelope};
use magentos_storage::{OutboxDelivery, OutboxDestination, Store};

use crate::{
    Handler, HandlerError, Worker, WorkerSettings,
    config::{ConfigError, read_positive, read_text, seconds},
};

/// Variable holding the NATS server URL, such as `nats://nats:4222`. Unset
/// leaves the bus off.
pub const NATS_URL_VARIABLE: &str = "MAGENTOS_NATS_URL";
/// Variable holding the name of the JetStream stream that keeps the events.
pub const EVENT_STREAM_VARIABLE: &str = "MAGENTOS_EVENT_STREAM";
/// Variable holding how many days the stream keeps an event.
pub const EVENT_RETENTION_VARIABLE: &str = "MAGENTOS_EVENT_RETENTION_DAYS";

const DEFAULT_EVENT_STREAM: &str = "MAGENTOS_EVENTS";
const DEFAULT_EVENT_RETENTION_DAYS: u32 = 30;
/// How long JetStream remembers a message id. It outlasts a lapsed claim and
/// the longest default retry delay, so most redeliveries are dropped there.
const DUPLICATE_WINDOW: Duration = Duration::from_secs(60 * 60);
const SECONDS_PER_DAY: u32 = 24 * 60 * 60;

/// Where and how long events are kept.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventBusSettings {
    /// NATS server URL.
    pub url: String,
    /// JetStream stream holding every event.
    pub stream: String,
    /// How long the stream keeps an event.
    pub retention: Duration,
}

impl EventBusSettings {
    /// Reads the settings from the process environment: `None` when
    /// [`NATS_URL_VARIABLE`] is unset or blank.
    pub fn from_env() -> Result<Option<Self>, ConfigError> {
        Self::from_lookup(|variable| std::env::var(variable).ok())
    }

    /// Reads the settings through `lookup`, which returns a variable's raw value.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, ConfigError> {
        let Some(url) = read_text(&lookup, NATS_URL_VARIABLE) else {
            return Ok(None);
        };
        let stream = read_text(&lookup, EVENT_STREAM_VARIABLE)
            .unwrap_or_else(|| DEFAULT_EVENT_STREAM.to_owned());
        if !is_stream_name(&stream) {
            return Err(ConfigError::InvalidStreamName(EVENT_STREAM_VARIABLE));
        }
        let days = read_positive(
            &lookup,
            EVENT_RETENTION_VARIABLE,
            DEFAULT_EVENT_RETENTION_DAYS,
        )?;
        let retention = seconds(
            days.checked_mul(SECONDS_PER_DAY)
                .ok_or(ConfigError::NotAPositiveNumber(EVENT_RETENTION_VARIABLE))?,
        );
        Ok(Some(Self {
            url,
            stream,
            retention,
        }))
    }
}

/// Whether JetStream accepts `name` as a stream name.
fn is_stream_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|character| character.is_whitespace() || ".*>/\\".contains(character))
}

/// Connects to NATS, makes sure the stream exists, and returns the worker
/// that publishes every event to it.
///
/// An existing stream is used as it is: changing its retention is an
/// operator's change, made with the NATS tools.
pub async fn event_bus_worker(
    store: Store,
    settings: WorkerSettings,
    bus: &EventBusSettings,
) -> Result<Worker, async_nats::Error> {
    let client = async_nats::connect(bus.url.as_str()).await?;
    let jetstream = jetstream::new(client);
    jetstream
        .get_or_create_stream(stream::Config {
            name: bus.stream.clone(),
            subjects: vec![EVENT_SUBJECTS.to_owned()],
            max_age: bus.retention,
            duplicate_window: DUPLICATE_WINDOW,
            ..Default::default()
        })
        .await?;
    tracing::info!(
        stream = bus.stream,
        "events are published to NATS JetStream"
    );
    Ok(Worker::for_every_event(
        store,
        settings,
        OutboxDestination::EventBus,
        std::sync::Arc::new(EventPublisher { jetstream }),
    ))
}

/// Publishes one event and waits for JetStream to store it.
struct EventPublisher {
    jetstream: jetstream::Context,
}

#[async_trait]
impl Handler for EventPublisher {
    fn event_type(&self) -> &'static str {
        EVENT_SUBJECTS
    }

    async fn handle(&self, delivery: &OutboxDelivery) -> Result<(), HandlerError> {
        let event = &delivery.event;
        let envelope = EventEnvelope::new(
            event.id,
            event.event_type.as_str(),
            event.aggregate_type.as_str(),
            event.aggregate_id,
            event.sequence,
            event.created_at,
            event.payload.clone(),
        );
        let body = serde_json::to_vec(&envelope)
            .map_err(|error| HandlerError::Permanent(format!("encoding the event: {error}")))?;
        let message = PublishMessage::build()
            .payload(body.into())
            .message_id(envelope.id.as_str());
        let acknowledgement = self
            .jetstream
            .send_publish(event.event_type.clone(), message)
            .await
            .map_err(|error| HandlerError::Retryable(format!("publishing the event: {error}")))?;
        acknowledgement.await.map_err(|error| {
            HandlerError::Retryable(format!("JetStream did not store the event: {error}"))
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use super::{
        EVENT_RETENTION_VARIABLE, EVENT_STREAM_VARIABLE, EventBusSettings, NATS_URL_VARIABLE,
    };
    use crate::ConfigError;

    fn settings(variables: &[(&str, &str)]) -> Result<Option<EventBusSettings>, ConfigError> {
        let variables: HashMap<String, String> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        EventBusSettings::from_lookup(|name| variables.get(name).cloned())
    }

    #[test]
    fn the_bus_is_off_without_a_nats_url() {
        assert_eq!(settings(&[]).unwrap(), None);
        assert_eq!(settings(&[(NATS_URL_VARIABLE, " ")]).unwrap(), None);
    }

    #[test]
    fn a_nats_url_turns_the_bus_on_with_defaults() {
        let bus = settings(&[(NATS_URL_VARIABLE, " nats://nats:4222\n")])
            .unwrap()
            .unwrap();

        assert_eq!(bus.url, "nats://nats:4222");
        assert_eq!(bus.stream, "MAGENTOS_EVENTS");
        assert_eq!(bus.retention, Duration::from_secs(30 * 24 * 60 * 60));
    }

    #[test]
    fn the_stream_and_retention_can_be_set() {
        let bus = settings(&[
            (NATS_URL_VARIABLE, "nats://localhost:4222"),
            (EVENT_STREAM_VARIABLE, "EVENTS_STAGING"),
            (EVENT_RETENTION_VARIABLE, "7"),
        ])
        .unwrap()
        .unwrap();

        assert_eq!(bus.stream, "EVENTS_STAGING");
        assert_eq!(bus.retention, Duration::from_secs(7 * 24 * 60 * 60));
    }

    #[test]
    fn refuses_stream_names_jetstream_rejects() {
        for name in [
            "io.magentos",
            "EVENTS*",
            "EVENTS>",
            "MY EVENTS",
            "a/b",
            "a\\b",
        ] {
            assert_eq!(
                settings(&[
                    (NATS_URL_VARIABLE, "nats://localhost:4222"),
                    (EVENT_STREAM_VARIABLE, name),
                ]),
                Err(ConfigError::InvalidStreamName(EVENT_STREAM_VARIABLE)),
                "{name}"
            );
        }
    }

    #[test]
    fn refuses_a_retention_that_is_not_a_positive_number_of_days() {
        for value in ["0", "-1", "forever", "4294967295"] {
            assert_eq!(
                settings(&[
                    (NATS_URL_VARIABLE, "nats://localhost:4222"),
                    (EVENT_RETENTION_VARIABLE, value),
                ]),
                Err(ConfigError::NotAPositiveNumber(EVENT_RETENTION_VARIABLE)),
                "{value}"
            );
        }
    }
}
