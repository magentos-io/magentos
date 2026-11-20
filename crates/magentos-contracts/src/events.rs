//! Events published on the event bus, NATS JetStream.
//!
//! Each message is one [`EventEnvelope`]: a CloudEvents 1.0 event in the
//! structured JSON format, published on the subject named by its type, such as
//! `io.magentos.organization.created.v1`. Delivery is at least once and in no
//! guaranteed order, so a consumer applies an event once per [`id`] and orders
//! the events of one aggregate by [`sequence`].
//!
//! [`id`]: EventEnvelope::id
//! [`sequence`]: EventEnvelope::sequence

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::MRN_PREFIX;

/// Subjects of every Magentos event: `io.magentos.<aggregate>.<event>.v<n>`.
pub const EVENT_SUBJECTS: &str = "io.magentos.>";
/// CloudEvents version of the envelope.
pub const CLOUD_EVENTS_VERSION: &str = "1.0";
/// The `source` of every event the control plane records.
pub const EVENT_SOURCE: &str = "/io.magentos/control-plane";

/// One event as the bus carries it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct EventEnvelope {
    /// CloudEvents version, [`CLOUD_EVENTS_VERSION`].
    pub specversion: String,
    /// Position of the event in the deployment's event history, in decimal.
    /// Unique per [`source`](Self::source), and the same on every redelivery.
    pub id: String,
    /// Producer of the event.
    pub source: String,
    /// Versioned event type, also the message's subject.
    #[serde(rename = "type")]
    pub event_type: String,
    /// Resource name of the aggregate, `mrn:io.magentos:<aggregate>:<uuid>`.
    pub subject: String,
    /// When the event was recorded.
    pub time: DateTime<Utc>,
    /// Media type of [`data`](Self::data).
    pub datacontenttype: String,
    /// Kind of aggregate, such as `organization`.
    pub aggregatetype: String,
    /// The aggregate.
    pub aggregateid: Uuid,
    /// Position of the event in its aggregate's history, from 1.
    pub sequence: i64,
    /// Event body.
    pub data: serde_json::Value,
}

impl EventEnvelope {
    /// Wraps the event at `position` of the history of the control plane.
    pub fn new(
        position: i64,
        event_type: impl Into<String>,
        aggregate_type: impl Into<String>,
        aggregate_id: Uuid,
        sequence: i64,
        time: DateTime<Utc>,
        data: serde_json::Value,
    ) -> Self {
        let aggregate_type = aggregate_type.into();
        Self {
            specversion: CLOUD_EVENTS_VERSION.to_owned(),
            id: position.to_string(),
            source: EVENT_SOURCE.to_owned(),
            event_type: event_type.into(),
            subject: format!("{MRN_PREFIX}{aggregate_type}:{aggregate_id}"),
            time,
            datacontenttype: "application/json".to_owned(),
            aggregatetype: aggregate_type,
            aggregateid: aggregate_id,
            sequence,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use uuid::Uuid;

    use super::EventEnvelope;

    #[test]
    fn an_envelope_is_a_structured_cloud_event() {
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        let time = Utc.with_ymd_and_hms(2026, 11, 20, 12, 0, 0).unwrap();

        let envelope = EventEnvelope::new(
            42,
            "io.magentos.organization.created.v1",
            "organization",
            id,
            1,
            time,
            json!({"name": "acme"}),
        );

        assert_eq!(
            serde_json::to_value(&envelope).unwrap(),
            json!({
                "specversion": "1.0",
                "id": "42",
                "source": "/io.magentos/control-plane",
                "type": "io.magentos.organization.created.v1",
                "subject": "mrn:io.magentos:organization:00000000-0000-4000-8000-000000000001",
                "time": "2026-11-20T12:00:00Z",
                "datacontenttype": "application/json",
                "aggregatetype": "organization",
                "aggregateid": "00000000-0000-4000-8000-000000000001",
                "sequence": 1,
                "data": {"name": "acme"},
            })
        );
    }
}
