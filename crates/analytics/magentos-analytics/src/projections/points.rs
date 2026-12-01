//! OpenTelemetry points agents sent: `fact_point`, one row per point, keyed
//! by the agent, the export's id, and the point's place in it.

use async_trait::async_trait;
use magentos_contracts::{EventEnvelope, PointsReported, TELEMETRY_POINTS_REPORTED};
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use super::{AGENT_SOURCE_PREFIX, payload};
use crate::projection::{Projection, ProjectionError};

/// Keeps the points.
pub struct Points;

#[async_trait]
impl Projection for Points {
    fn name(&self) -> &'static str {
        "points"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == TELEMETRY_POINTS_REPORTED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let agent = event
            .source
            .strip_prefix(AGENT_SOURCE_PREFIX)
            .and_then(|id| Uuid::parse_str(id).ok());
        let (Some(agent), Ok(event_id)) = (agent, Uuid::parse_str(&event.id)) else {
            return Err(ProjectionError::Payload(serde::de::Error::custom(
                "points name their agent as their source and have a UUID for an id",
            )));
        };
        let reported: PointsReported = payload(event)?;
        for (ordinal, point) in reported.points.iter().enumerate() {
            let kind = serde_json::to_value(point.kind)?;
            sqlx::query(
                "INSERT INTO fact_point
                     (agent_id, event_id, ordinal, project_id, name, unit, kind, service, at,
                      value, count, attributes)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                 ON CONFLICT DO NOTHING",
            )
            .bind(agent)
            .bind(event_id)
            .bind(i32::try_from(ordinal).unwrap_or(i32::MAX))
            .bind(reported.project_id.0)
            .bind(&point.name)
            .bind(&point.unit)
            .bind(kind.as_str())
            .bind(&point.service)
            .bind(point.at)
            .bind(point.value)
            .bind(point.count.map(|count| count as f64))
            .bind(Json(&point.attributes))
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_point")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
