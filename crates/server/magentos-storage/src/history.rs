//! The event history, read in pages for consumers that rebuild what the bus
//! no longer retains.

use chrono::{DateTime, Utc};
use magentos_contracts::{EventEnvelope, ListEventsResponse};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{StorageError, Store};

#[derive(FromRow)]
struct EventRow {
    id: i64,
    aggregate_type: String,
    aggregate_id: Uuid,
    sequence: i64,
    event_type: String,
    payload: Json<serde_json::Value>,
    created_at: DateTime<Utc>,
}

impl Store {
    /// Returns up to `limit` events recorded after position `after`, as the
    /// envelopes the bus carries.
    pub async fn events_after(
        &self,
        after: i64,
        limit: u32,
    ) -> Result<ListEventsResponse, StorageError> {
        // One more than asked tells whether another page follows.
        let mut rows = sqlx::query_as::<_, EventRow>(
            "SELECT id, aggregate_type, aggregate_id, sequence, event_type, payload, created_at
             FROM events WHERE id > $1 ORDER BY id LIMIT $2",
        )
        .bind(after)
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await?;
        let has_more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let next_after = rows.last().map_or(after, |row| row.id);
        let events = rows
            .into_iter()
            .map(|row| {
                EventEnvelope::new(
                    row.id,
                    row.event_type,
                    row.aggregate_type,
                    row.aggregate_id,
                    row.sequence,
                    row.created_at,
                    row.payload.0,
                )
            })
            .collect();
        Ok(ListEventsResponse {
            events,
            next_after,
            has_more,
        })
    }
}
