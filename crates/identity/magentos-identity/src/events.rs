//! What the identity service learns from the control plane's events.
//!
//! A durable JetStream consumer reads the agent and deletion events (of
//! agents, projects, and users) from the
//! stream the worker publishes to. Each event is applied in one transaction
//! with the record of its id, so a redelivery changes nothing, and is
//! acknowledged only after that transaction commits.

use std::time::Duration;

use async_nats::jetstream::{self, AckKind, consumer::pull};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use magentos_contracts::{AgentId, EventEnvelope, ProjectId, UserId};
use serde::Deserialize;
use sqlx::PgPool;
use tokio::sync::watch;

use crate::{
    accounts,
    agents::{self, DeletedBy, KnownAgent},
    db,
};

/// Default name of the identity service's durable consumer.
pub const CONSUMER_NAME: &str = "magentos-identity";
/// The subjects it reads.
pub const SUBJECTS: [&str; 2] = ["io.magentos.agent.>", "io.magentos.resource.deleted.v1"];
/// Operation the change log attributes applied events to.
const APPLY_OPERATION: &str = "events.apply";
/// How long to wait before reconnecting after the stream failed.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// How long a delivered event may stay unacknowledged before redelivery.
const ACK_WAIT: Duration = Duration::from_secs(30);

/// Where the events come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventSettings {
    /// NATS server URL.
    pub url: String,
    /// The JetStream stream the worker publishes to.
    pub stream: String,
    /// The durable consumer's name; replicas of one deployment share it.
    pub consumer: String,
}

/// Why an event could not be applied.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// The database failed; the event is redelivered.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    /// The event does not hold what its type promises; it is skipped.
    #[error("the event payload is not valid: {0}")]
    Payload(#[from] serde_json::Error),
}

/// The fields of an agent event the identity service keeps.
#[derive(Deserialize)]
struct AgentPayload {
    id: AgentId,
    project_id: ProjectId,
    disabled_at: Option<DateTime<Utc>>,
    #[serde(default)]
    owner_id: Option<UserId>,
    #[serde(default)]
    name: Option<String>,
}

/// Applies one event, once. Returns whether it changed anything: `false` for
/// a redelivery or an event of no interest.
pub async fn apply(pool: &PgPool, event: &EventEnvelope) -> Result<bool, ApplyError> {
    let mut transaction = db::begin_change(pool, APPLY_OPERATION, Some(&event.source)).await?;
    let first = sqlx::query(
        "INSERT INTO consumed_events (event_id, event_type) VALUES ($1, $2)
         ON CONFLICT (event_id) DO NOTHING",
    )
    .bind(&event.id)
    .bind(&event.event_type)
    .execute(&mut *transaction)
    .await?
    .rows_affected()
        == 1;
    if !first {
        return Ok(false);
    }

    let applied = match (event.event_type.as_str(), event.aggregatetype.as_str()) {
        (
            "io.magentos.agent.created.v1"
            | "io.magentos.agent.updated.v1"
            | "io.magentos.agent.disabled.v1",
            _,
        ) => {
            let agent: AgentPayload = serde_json::from_value(event.data.clone())?;
            agents::record_agent(
                &mut transaction,
                KnownAgent {
                    agent_id: agent.id,
                    project_id: agent.project_id,
                    disabled_at: agent.disabled_at,
                    owner_id: agent.owner_id,
                    name: agent.name,
                },
            )
            .await?;
            true
        }
        ("io.magentos.resource.deleted.v1", "agent") => {
            agents::record_deletion(&mut transaction, DeletedBy::Agent, event.aggregateid).await?;
            true
        }
        ("io.magentos.resource.deleted.v1", "user") => {
            accounts::record_deletion(&mut transaction, event.aggregateid).await?;
            true
        }
        ("io.magentos.resource.deleted.v1", "project") => {
            agents::record_deletion(&mut transaction, DeletedBy::Project, event.aggregateid)
                .await?;
            true
        }
        _ => false,
    };
    transaction.commit().await?;
    Ok(applied)
}

/// Consumes events until `shutdown` turns `true`, reconnecting after a
/// failure. Never returns an error: the service keeps exchanging keys for
/// the agents it knows while the bus is away.
pub async fn consume(pool: PgPool, settings: EventSettings, mut shutdown: watch::Receiver<bool>) {
    loop {
        let run = consume_once(&pool, &settings);
        tokio::select! {
            result = run => {
                if let Err(error) = result {
                    tracing::warn!(%error, "reading control plane events failed; retrying");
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

async fn consume_once(pool: &PgPool, settings: &EventSettings) -> Result<(), async_nats::Error> {
    let client = async_nats::connect(&settings.url).await?;
    let stream = jetstream::new(client).get_stream(&settings.stream).await?;
    let consumer = stream
        .get_or_create_consumer(
            &settings.consumer,
            pull::Config {
                durable_name: Some(settings.consumer.clone()),
                filter_subjects: SUBJECTS
                    .iter()
                    .map(|subject| (*subject).to_owned())
                    .collect(),
                ack_wait: ACK_WAIT,
                ..Default::default()
            },
        )
        .await?;
    tracing::info!(stream = %settings.stream, "reading control plane events");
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
        match apply(pool, &event).await {
            Ok(_) => message.ack().await?,
            Err(ApplyError::Payload(error)) => {
                tracing::error!(%error, id = %event.id, event_type = %event.event_type, "skipping an event whose payload is not valid");
                message.ack_with(AckKind::Term).await?;
            }
            Err(ApplyError::Database(error)) => {
                tracing::warn!(%error, id = %event.id, "applying an event failed; it will be redelivered");
                message.ack_with(AckKind::Nak(Some(RETRY_DELAY))).await?;
            }
        }
    }
    Ok(())
}
