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

use crate::{MRN_PREFIX, ValidationError, validate_list_limit};

/// Subjects of every Magentos event: `io.magentos.<aggregate>.<event>.v<n>`.
pub const EVENT_SUBJECTS: &str = "io.magentos.>";
/// CloudEvents version of the envelope.
pub const CLOUD_EVENTS_VERSION: &str = "1.0";
/// The `source` of every event the control plane records.
pub const EVENT_SOURCE: &str = "/io.magentos/control-plane";

/// Events a page of `GET /v1/events` returns when no limit is asked.
pub const DEFAULT_EVENT_PAGE: u32 = 500;
/// The most events one page returns; a larger limit is lowered to it.
pub const MAX_EVENT_PAGE: u32 = 1000;

/// `GET /v1/events`: a page of the event history, oldest first, to rebuild
/// what the bus no longer retains.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ListEventsQuery {
    /// Return the events after this position: 0, or omitted, for the first
    /// page, then the previous page's `next_after`.
    pub after: Option<i64>,
    /// Events per page, [`DEFAULT_EVENT_PAGE`] by default, at most
    /// [`MAX_EVENT_PAGE`].
    pub limit: Option<u32>,
}

/// Verifies a page request and returns how many events to read.
pub fn validate_list_events(query: &ListEventsQuery) -> Result<u32, ValidationError> {
    if query.after.is_some_and(|after| after < 0) {
        return Err(ValidationError::InvalidEventPosition);
    }
    validate_list_limit(query.limit)?;
    Ok(query
        .limit
        .unwrap_or(DEFAULT_EVENT_PAGE)
        .min(MAX_EVENT_PAGE))
}

/// A page of the event history.
///
/// Each event is the envelope the bus carries, with the same `id`, so a
/// consumer that reads both deduplicates them. A position is taken when an
/// event is recorded, before its transaction commits: a page may miss an
/// event still committing behind a later one, which the bus delivers.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ListEventsResponse {
    /// The events, by position.
    pub events: Vec<EventEnvelope>,
    /// Position to continue from: the last event's, or the `after` asked when
    /// the page is empty. Keep it to resume later.
    pub next_after: i64,
    /// Whether more events are recorded after this page.
    pub has_more: bool,
}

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

    use super::{
        EventEnvelope, ListEventsQuery, MAX_EVENT_PAGE, ValidationError, validate_list_events,
    };

    #[test]
    fn an_event_page_is_bounded_and_starts_at_a_real_position() {
        let page = |after, limit| validate_list_events(&ListEventsQuery { after, limit });

        assert_eq!(page(None, None), Ok(500));
        assert_eq!(page(Some(0), Some(10)), Ok(10));
        assert_eq!(page(Some(7), Some(1_000_000)), Ok(MAX_EVENT_PAGE));
        assert_eq!(
            page(Some(-1), None),
            Err(ValidationError::InvalidEventPosition)
        );
        assert_eq!(page(None, Some(0)), Err(ValidationError::InvalidListLimit));
    }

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
