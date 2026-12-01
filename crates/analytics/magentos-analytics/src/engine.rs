//! Running compiled queries. PostgreSQL answers them today; another engine,
//! such as a columnar store, would implement [`QueryEngine`] over the same
//! compiled queries' meaning.

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use magentos_contracts::{ColumnKind, MetricResult};
use serde_json::Value;
use sqlx::{PgPool, Row, postgres::PgRow};

use crate::{
    auth::Scope,
    db,
    error::AnalyticsError,
    freshness,
    semantic::{Bind, Compiled},
};

/// Answers compiled queries.
#[async_trait]
pub trait QueryEngine: Send + Sync {
    /// Runs `compiled` for a caller limited to `scope`, keeping at most
    /// `limit` rows.
    async fn run(
        &self,
        compiled: &Compiled,
        scope: Scope,
        limit: u32,
    ) -> Result<MetricResult, AnalyticsError>;
}

/// The PostgreSQL engine, over the analytics database's query views.
pub struct PostgresEngine {
    pool: PgPool,
}

impl PostgresEngine {
    /// An engine over `pool`.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// What PostgreSQL's planner expects `compiled` to cost, in its own
    /// units, as `scope` would run it; nothing is run.
    pub async fn planned_cost(
        &self,
        compiled: &Compiled,
        scope: Scope,
    ) -> Result<f64, AnalyticsError> {
        let mut transaction = db::begin_read(&self.pool, scope).await?;
        let explain = format!("EXPLAIN (FORMAT JSON) {}", compiled.sql);
        let mut statement = sqlx::query_scalar::<_, sqlx::types::Json<serde_json::Value>>(&explain);
        for bind in &compiled.binds {
            statement = match bind {
                Bind::Text(value) => statement.bind(value),
                Bind::Texts(values) => statement.bind(values),
                Bind::Time(value) => statement.bind(value),
                Bind::Float(value) => statement.bind(value),
                Bind::Integer(value) => statement.bind(value),
                Bind::Uuid(value) => statement.bind(value),
            };
        }
        let plan = statement.fetch_one(&mut *transaction).await?;
        transaction.rollback().await?;
        Ok(plan.0[0]["Plan"]["Total Cost"]
            .as_f64()
            .unwrap_or(f64::INFINITY))
    }
}

#[async_trait]
impl QueryEngine for PostgresEngine {
    async fn run(
        &self,
        compiled: &Compiled,
        scope: Scope,
        limit: u32,
    ) -> Result<MetricResult, AnalyticsError> {
        let freshness = freshness::current(&self.pool).await?;
        let mut transaction = db::begin_read(&self.pool, scope).await?;
        let mut statement = sqlx::query(&compiled.sql);
        for bind in &compiled.binds {
            statement = match bind {
                Bind::Text(value) => statement.bind(value),
                Bind::Texts(values) => statement.bind(values),
                Bind::Time(value) => statement.bind(value),
                Bind::Float(value) => statement.bind(value),
                Bind::Integer(value) => statement.bind(value),
                Bind::Uuid(value) => statement.bind(value),
            };
        }
        let fetched = statement
            .fetch_all(&mut *transaction)
            .await
            .map_err(over_budget)?;
        transaction.rollback().await?;

        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let truncated = fetched.len() > limit;
        let rows = fetched
            .iter()
            .take(limit)
            .map(|row| values(compiled, row))
            .collect::<Result<_, sqlx::Error>>()?;
        Ok(MetricResult {
            columns: compiled.columns.clone(),
            rows,
            truncated,
            freshness,
        })
    }
}

/// A query cancelled by its timeout is over its budget, not a failure.
fn over_budget(error: sqlx::Error) -> AnalyticsError {
    match &error {
        sqlx::Error::Database(database) if database.code().as_deref() == Some("57014") => {
            AnalyticsError::OverBudget
        }
        _ => AnalyticsError::Database(error),
    }
}

fn values(compiled: &Compiled, row: &PgRow) -> Result<Vec<Value>, sqlx::Error> {
    compiled
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            Ok(match column.kind {
                ColumnKind::Time => row
                    .try_get::<Option<DateTime<Utc>>, _>(index)?
                    .map_or(Value::Null, |time| {
                        Value::String(time.to_rfc3339_opts(SecondsFormat::Secs, true))
                    }),
                ColumnKind::Dimension => row
                    .try_get::<Option<String>, _>(index)?
                    .map_or(Value::Null, Value::String),
                ColumnKind::Metric => row
                    .try_get::<Option<f64>, _>(index)?
                    .filter(|value| value.is_finite())
                    .map_or(Value::Null, Value::from),
            })
        })
        .collect()
}
