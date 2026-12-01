//! Metrics defined through the API: versioned, for the deployment or one
//! project, and refused when their planned cost exceeds the budget.

use chrono::{DateTime, Duration, DurationRound, Utc};
use magentos_contracts::{
    AnalyticsName, DefineMetricRequest, DefinedMetric, MetricQuery, MetricSpec, ProjectId,
    TimeGrain, TimeRange,
};
use sqlx::{PgPool, types::Json};
use uuid::Uuid;

use crate::{
    auth::Scope,
    db,
    engine::PostgresEngine,
    error::AnalyticsError,
    semantic::{Catalog, MetricDefinition, compile},
};

/// Planned cost a defined metric may reach on its reference query, in
/// PostgreSQL's planner units: far above what the built-in metrics plan, far
/// below a scan that would stall the service.
pub const DEFAULT_BUDGET: f64 = 5_000_000.0;
/// How far back the reference query reads.
const REFERENCE_DAYS: i64 = 90;
/// Most dimensions a query groups by, and so the reference query too.
const REFERENCE_GROUPS: usize = 3;

#[derive(sqlx::FromRow)]
struct Row {
    version: i32,
    project_id: Option<Uuid>,
    definition: Json<MetricSpec>,
    defined_by: String,
    defined_at: DateTime<Utc>,
}

impl From<Row> for DefinedMetric {
    fn from(row: Row) -> Self {
        Self {
            spec: row.definition.0,
            project: row.project_id.map(ProjectId),
            version: u32::try_from(row.version).unwrap_or_default(),
            defined_by: row.defined_by,
            defined_at: row.defined_at,
        }
    }
}

/// The latest version of every metric `scope` sees.
pub async fn load(pool: &PgPool, scope: Scope) -> Result<Vec<DefinedMetric>, AnalyticsError> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT version, project_id, definition, defined_by, defined_at
         FROM (SELECT DISTINCT ON (name) *
               FROM metric_definitions
               ORDER BY name, version DESC) latest
         WHERE $1::uuid IS NULL OR project_id IS NULL OR project_id = $1
         ORDER BY name",
    )
    .bind(scope.project().map(|project| project.0))
    .fetch_all(pool)
    .await?;
    // A project's metric is for that project; the deployment sees them all.
    Ok(rows.into_iter().map(DefinedMetric::from).collect())
}

/// `base` with the metrics `scope` sees added. A stored definition that no
/// longer checks, after a source changed, is left out rather than failing
/// every query.
pub async fn catalog(
    base: &Catalog,
    pool: &PgPool,
    scope: Scope,
) -> Result<Catalog, AnalyticsError> {
    let mut catalog = base.clone();
    for metric in load(pool, scope).await? {
        match MetricDefinition::try_from(&metric.spec) {
            Ok(definition) => {
                if let Err(error) = catalog.add(definition) {
                    tracing::warn!(%error, "a defined metric no longer checks");
                }
            }
            Err(error) => tracing::warn!(%error, "a defined metric no longer reads"),
        }
    }
    Ok(catalog)
}

/// Records `request` as the next version of its metric, after checking it
/// and its planned cost; the same definition again answers the current
/// version. The second value says whether a version was added.
pub async fn define(
    pool: &PgPool,
    base: &Catalog,
    budget: f64,
    actor: &str,
    request: DefineMetricRequest,
) -> Result<(DefinedMetric, bool), AnalyticsError> {
    let name = request.spec.name.clone();
    if base.contains(&name) {
        return Err(AnalyticsError::Conflict(format!(
            "{name} is built in or configured by the deployment; define another name"
        )));
    }
    let definition = MetricDefinition::try_from(&request.spec)?;
    let mut catalog = Catalog::default();
    catalog.add(definition)?;
    let scope = request.project.map_or(Scope::Deployment, Scope::Project);
    let cost = PostgresEngine::new(pool.clone())
        .planned_cost(
            &compile(&catalog, &reference(&catalog, &name)?, scope, 1000)?,
            scope,
        )
        .await?;
    if cost > budget {
        return Err(AnalyticsError::OverBudget);
    }

    let current = latest(pool, &name).await?;
    if let Some(current) = &current
        && current.spec == request.spec
        && current.project == request.project
    {
        return Ok((current.clone(), false));
    }
    let mut transaction = db::begin_change(pool, "metrics.define", Some(actor)).await?;
    let row: Row = sqlx::query_as(
        "INSERT INTO metric_definitions (name, version, project_id, definition, defined_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING version, project_id, definition, defined_by, defined_at",
    )
    .bind(name.as_str())
    .bind(current.map_or(1, |current| {
        i32::try_from(current.version).unwrap_or(i32::MAX - 1) + 1
    }))
    .bind(request.project.map(|project| project.0))
    .bind(Json(&request.spec))
    .bind(actor)
    .fetch_one(&mut *transaction)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(database) if database.is_unique_violation() => {
            AnalyticsError::Conflict(format!("{name} changed meanwhile; define it again"))
        }
        _ => AnalyticsError::Database(error),
    })?;
    transaction.commit().await?;
    Ok((DefinedMetric::from(row), true))
}

async fn latest(
    pool: &PgPool,
    name: &AnalyticsName,
) -> Result<Option<DefinedMetric>, AnalyticsError> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT version, project_id, definition, defined_by, defined_at
         FROM metric_definitions WHERE name = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(name.as_str())
    .fetch_optional(pool)
    .await?;
    Ok(row.map(DefinedMetric::from))
}

/// The query a definition's cost is planned on: the last 90 days by day,
/// grouped by as many of its dimensions as a query may.
fn reference(catalog: &Catalog, name: &AnalyticsName) -> Result<MetricQuery, AnalyticsError> {
    let metric = catalog
        .get(name)
        .ok_or_else(|| AnalyticsError::Conflict(format!("{name} vanished")))?;
    let to = Utc::now()
        .duration_trunc(Duration::hours(1))
        .unwrap_or_else(|_| Utc::now());
    Ok(MetricQuery {
        metrics: vec![name.clone()],
        group_by: metric
            .source
            .dimensions
            .iter()
            .take(REFERENCE_GROUPS)
            .filter_map(|(dimension, _)| AnalyticsName::new(*dimension).ok())
            .collect(),
        filters: Vec::new(),
        time: TimeRange {
            from: to - Duration::days(REFERENCE_DAYS),
            to,
            grain: Some(TimeGrain::Day),
        },
        limit: None,
    })
}
