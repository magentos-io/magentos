//! Running projections: applying an event to one, in order when it needs it,
//! and rebuilding one from the recorded events.

use std::sync::Arc;

use magentos_contracts::EventEnvelope;
use sqlx::{FromRow, PgPool, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    db,
    projection::{Projection, ProjectionError},
};

/// Events replayed per query during a rebuild.
const REPLAY_BATCH: i64 = 1000;

/// A recorded event, as `raw_events` holds it.
#[derive(FromRow)]
struct RawEvent {
    source: String,
    id: String,
    event_type: String,
    subject: String,
    aggregate_type: String,
    aggregate_id: Uuid,
    sequence: i64,
    time: chrono::DateTime<chrono::Utc>,
    data: Json<serde_json::Value>,
}

const RAW_COLUMNS: &str =
    "source, id, event_type, subject, aggregate_type, aggregate_id, sequence, time, data";

impl From<RawEvent> for EventEnvelope {
    fn from(raw: RawEvent) -> Self {
        let mut event = EventEnvelope::new(
            0,
            raw.event_type,
            raw.aggregate_type,
            raw.aggregate_id,
            raw.sequence,
            raw.time,
            raw.data.0,
        );
        event.id = raw.id;
        event.source = raw.source;
        event.subject = raw.subject;
        event
    }
}

/// Applies `event`, already recorded in `raw_events` by this transaction, to
/// `projection`.
///
/// An ordered projection gets each aggregate's events in `sequence` order
/// only: an event that arrives early waits in `raw_events`, and the one that
/// fills the gap applies those that waited behind it.
pub async fn project(
    transaction: &mut Transaction<'_, Postgres>,
    projection: &dyn Projection,
    event: &EventEnvelope,
) -> Result<(), ProjectionError> {
    if !projection.ordered() {
        return projection.apply(transaction, event).await;
    }
    sqlx::query(
        "INSERT INTO projection_positions (projection, aggregate_type, aggregate_id, sequence)
         VALUES ($1, $2, $3, 0) ON CONFLICT DO NOTHING",
    )
    .bind(projection.name())
    .bind(&event.aggregatetype)
    .bind(event.aggregateid)
    .execute(&mut **transaction)
    .await?;
    // Locks the position, so two events of one aggregate apply one at a time.
    let mut position: i64 = sqlx::query_scalar(
        "SELECT sequence FROM projection_positions
         WHERE projection = $1 AND aggregate_type = $2 AND aggregate_id = $3 FOR UPDATE",
    )
    .bind(projection.name())
    .bind(&event.aggregatetype)
    .bind(event.aggregateid)
    .fetch_one(&mut **transaction)
    .await?;
    if event.sequence != position + 1 {
        return Ok(());
    }
    projection.apply(transaction, event).await?;
    position = event.sequence;
    while let Some(next) = sqlx::query_as::<_, RawEvent>(&format!(
        "SELECT {RAW_COLUMNS} FROM raw_events
         WHERE aggregate_type = $1 AND aggregate_id = $2 AND sequence = $3"
    ))
    .bind(&event.aggregatetype)
    .bind(event.aggregateid)
    .bind(position + 1)
    .fetch_optional(&mut **transaction)
    .await?
    {
        let next = EventEnvelope::from(next);
        if projection.reads(&next.event_type) {
            projection.apply(transaction, &next).await?;
        }
        position += 1;
    }
    sqlx::query(
        "UPDATE projection_positions SET sequence = $4
         WHERE projection = $1 AND aggregate_type = $2 AND aggregate_id = $3",
    )
    .bind(projection.name())
    .bind(&event.aggregatetype)
    .bind(event.aggregateid)
    .bind(position)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Rebuilds each projection whose recorded version differs from its code's,
/// and returns the names of those it rebuilt.
pub async fn prepare(
    pool: &PgPool,
    projections: &[Arc<dyn Projection>],
) -> Result<Vec<&'static str>, ProjectionError> {
    let mut rebuilt = Vec::new();
    for projection in projections {
        let recorded: Option<i32> =
            sqlx::query_scalar("SELECT version FROM projection_state WHERE name = $1")
                .bind(projection.name())
                .fetch_optional(pool)
                .await?;
        if recorded != Some(projection.version()) {
            rebuild(pool, projection.as_ref()).await?;
            rebuilt.push(projection.name());
        }
    }
    Ok(rebuilt)
}

/// Deletes what `projection` wrote and replays every recorded event into it,
/// in one transaction: queries keep reading the old facts until it commits.
///
/// New events wait meanwhile, so none is recorded between the replay and the
/// commit without being projected.
pub async fn rebuild(pool: &PgPool, projection: &dyn Projection) -> Result<u64, ProjectionError> {
    let mut transaction = db::begin_change(pool, "projections.rebuild", None).await?;
    sqlx::query("LOCK TABLE raw_events IN SHARE MODE")
        .execute(&mut *transaction)
        .await?;
    projection.reset(&mut transaction).await?;
    // Its facts may all change: every rolled-up hour is recomputed.
    crate::rollups::invalidate(&mut transaction).await?;
    sqlx::query("DELETE FROM projection_positions WHERE projection = $1")
        .bind(projection.name())
        .execute(&mut *transaction)
        .await?;

    let mut replayed = 0;
    let mut after: Option<(String, Uuid, i64)> = None;
    loop {
        let batch = sqlx::query_as::<_, RawEvent>(&format!(
            "SELECT {RAW_COLUMNS} FROM raw_events
             WHERE $1::text IS NULL OR (aggregate_type, aggregate_id, sequence) > ($1, $2, $3)
             ORDER BY aggregate_type, aggregate_id, sequence
             LIMIT $4"
        ))
        .bind(after.as_ref().map(|(kind, _, _)| kind.clone()))
        .bind(after.as_ref().map(|(_, id, _)| *id))
        .bind(after.as_ref().map(|(_, _, sequence)| *sequence))
        .bind(REPLAY_BATCH)
        .fetch_all(&mut *transaction)
        .await?;
        let Some(last) = batch.last() else {
            break;
        };
        after = Some((
            last.aggregate_type.clone(),
            last.aggregate_id,
            last.sequence,
        ));
        for raw in batch {
            let event = EventEnvelope::from(raw);
            if !projection.reads(&event.event_type) {
                continue;
            }
            // Refused live, the event would be in `dead_events`, not here:
            // one refused now was recorded by an older version of the code.
            match project(&mut transaction, projection, &event).await {
                Ok(()) => replayed += 1,
                Err(ProjectionError::Payload(error)) => {
                    tracing::warn!(%error, id = %event.id, "skipping an event the rebuild cannot read");
                }
                Err(error) => return Err(error),
            }
        }
    }

    sqlx::query(
        "INSERT INTO projection_state (name, version, status) VALUES ($1, $2, 'live')
         ON CONFLICT (name) DO UPDATE
         SET version = EXCLUDED.version, status = 'live', updated_at = now()",
    )
    .bind(projection.name())
    .bind(projection.version())
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    tracing::info!(
        projection = projection.name(),
        replayed,
        "rebuilt a projection"
    );
    Ok(replayed)
}
