//! `POST /analytics/v1/otlp/v1/metrics`: the OTLP/HTTP receiver for metrics,
//! in OTLP's JSON encoding.
//!
//! An agent's OpenTelemetry exporter sends its points with the agent's
//! token. Each export becomes one CloudEvent from the agent,
//! [`TELEMETRY_POINTS_REPORTED`], applied with `trust = reported`: no
//! decision rests on it (docs/adr/0004). Its id derives from what it holds,
//! so an exporter retrying the same export records it once.
//!
//! Kept: gauges, and sums and histograms with delta temporality. Refused,
//! and counted in the answer's `partialSuccess`: cumulative sums and
//! histograms (send delta), exponential histograms, summaries, and points
//! older than a day or ahead of the clock.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};
use magentos_auth_token::TokenKind;
use magentos_contracts::{
    EventEnvelope, MAX_EXPORT_POINTS, MAX_POINT_ATTRIBUTE_VALUE, MAX_POINT_ATTRIBUTES, PointKind,
    PointsReported, ProjectId, ReportedPoint, TELEMETRY_POINTS_REPORTED, Trust, ValidationError,
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use sqlx::PgPool;
use tokio::sync::watch;

use crate::{
    auth::Caller, db, error::AnalyticsError, ingest::CLOCK_SKEW, pipeline::Pipeline,
    projections::AGENT_SOURCE_PREFIX,
};

/// How old a point may be.
const MAX_AGE: Duration = Duration::days(1);
/// Longest instrument name and unit kept.
const MAX_NAME: usize = 255;
const MAX_UNIT: usize = 63;
const MAX_ATTRIBUTE_KEY: usize = 128;

/// `ExportMetricsServiceRequest`.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportRequest {
    resource_metrics: Vec<ResourceMetrics>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ResourceMetrics {
    resource: Resource,
    scope_metrics: Vec<ScopeMetrics>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Resource {
    attributes: Vec<KeyValue>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ScopeMetrics {
    metrics: Vec<Metric>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Metric {
    name: String,
    unit: String,
    gauge: Option<Points<NumberPoint>>,
    sum: Option<Points<NumberPoint>>,
    histogram: Option<Points<HistogramPoint>>,
    exponential_histogram: Option<Points<Value>>,
    summary: Option<Points<Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Points<P> {
    #[serde(default = "Vec::new")]
    data_points: Vec<P>,
    #[serde(default)]
    aggregation_temporality: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NumberPoint {
    #[serde(default)]
    attributes: Vec<KeyValue>,
    #[serde(default, deserialize_with = "number")]
    time_unix_nano: Option<u64>,
    #[serde(default)]
    as_double: Option<Value>,
    #[serde(default, deserialize_with = "number")]
    as_int: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistogramPoint {
    #[serde(default)]
    attributes: Vec<KeyValue>,
    #[serde(default, deserialize_with = "number")]
    time_unix_nano: Option<u64>,
    #[serde(default, deserialize_with = "number")]
    count: Option<u64>,
    #[serde(default)]
    sum: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KeyValue {
    key: String,
    value: Value,
}

/// A 64-bit integer, which OTLP's JSON writes as a string or a number.
fn number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    })
}

/// A double, which OTLP's JSON writes as a number, or as a string for the
/// values JSON lacks; only finite ones are kept.
fn double(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
    .filter(|value: &f64| value.is_finite())
}

/// An `AnyValue` as text.
fn text(value: &Value) -> Option<String> {
    let (kind, inner) = value.as_object()?.iter().next()?;
    let text = match (kind.as_str(), inner) {
        ("stringValue", Value::String(text)) => text.clone(),
        ("boolValue" | "intValue" | "doubleValue", inner) => match inner {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        },
        _ => return None,
    };
    Some(text.chars().take(MAX_POINT_ATTRIBUTE_VALUE).collect())
}

fn attributes(list: &[KeyValue]) -> BTreeMap<String, String> {
    let mut kept = BTreeMap::new();
    for attribute in list {
        if attribute.key.is_empty() || attribute.key.len() > MAX_ATTRIBUTE_KEY {
            continue;
        }
        if let Some(value) = text(&attribute.value) {
            kept.insert(attribute.key.clone(), value);
        }
    }
    kept.into_iter().take(MAX_POINT_ATTRIBUTES).collect()
}

/// Whether a temporality names delta: `1`, or its enum name.
fn delta(temporality: Option<&Value>) -> bool {
    match temporality {
        Some(Value::Number(number)) => number.as_u64() == Some(1),
        Some(Value::String(name)) => name == "AGGREGATION_TEMPORALITY_DELTA",
        _ => false,
    }
}

/// What an export holds, sorted: the points kept, and why others were not.
#[derive(Debug, Default, PartialEq)]
pub struct Sorted {
    /// Points to record.
    pub points: Vec<ReportedPoint>,
    /// Points refused.
    pub rejected: u64,
    /// Why, for the sender: the first reason met.
    pub reason: Option<String>,
}

impl Sorted {
    fn reject(&mut self, count: usize, reason: &str) {
        if count == 0 {
            return;
        }
        self.rejected += u64::try_from(count).unwrap_or(u64::MAX);
        if self.reason.is_none() {
            self.reason = Some(reason.to_owned());
        }
    }
}

/// Sorts the points of `request` as received at `now`.
pub fn sort(request: &ExportRequest, now: DateTime<Utc>) -> Result<Sorted, ValidationError> {
    let mut sorted = Sorted::default();
    let total: usize = request
        .resource_metrics
        .iter()
        .flat_map(|resource| &resource.scope_metrics)
        .flat_map(|scope| &scope.metrics)
        .map(|metric| {
            metric
                .gauge
                .as_ref()
                .map_or(0, |points| points.data_points.len())
                + metric
                    .sum
                    .as_ref()
                    .map_or(0, |points| points.data_points.len())
                + metric
                    .histogram
                    .as_ref()
                    .map_or(0, |points| points.data_points.len())
                + metric
                    .exponential_histogram
                    .as_ref()
                    .map_or(0, |points| points.data_points.len())
                + metric
                    .summary
                    .as_ref()
                    .map_or(0, |points| points.data_points.len())
        })
        .sum();
    if total > MAX_EXPORT_POINTS {
        return Err(ValidationError::TooManyPoints);
    }
    for resource in &request.resource_metrics {
        let service = resource
            .resource
            .attributes
            .iter()
            .find(|attribute| attribute.key == "service.name")
            .and_then(|attribute| text(&attribute.value));
        for metric in resource
            .scope_metrics
            .iter()
            .flat_map(|scope| &scope.metrics)
        {
            sort_metric(&mut sorted, metric, service.as_ref(), now);
        }
    }
    Ok(sorted)
}

fn sort_metric(sorted: &mut Sorted, metric: &Metric, service: Option<&String>, now: DateTime<Utc>) {
    let count = |points: &Option<Points<Value>>| points.as_ref().map_or(0, |p| p.data_points.len());
    sorted.reject(
        count(&metric.exponential_histogram),
        "exponential histograms are not kept",
    );
    sorted.reject(count(&metric.summary), "summaries are not kept");
    let named = !metric.name.is_empty() && metric.name.len() <= MAX_NAME;
    let unit: String = metric.unit.chars().take(MAX_UNIT).collect();
    let keep = |sorted: &mut Sorted,
                kind: PointKind,
                time: Option<u64>,
                value: Option<f64>,
                count: Option<u64>,
                list: &[KeyValue]| {
        if !named {
            return sorted.reject(1, "an instrument has a name of 1 to 255 bytes");
        }
        let at = time
            .and_then(|nanos| i64::try_from(nanos).ok())
            .map(DateTime::from_timestamp_nanos);
        let Some(at) = at.filter(|at| *at >= now - MAX_AGE && *at <= now + CLOCK_SKEW) else {
            return sorted.reject(1, "a point is timed within the last day");
        };
        let Some(value) = value else {
            return sorted.reject(1, "a point has a finite value");
        };
        sorted.points.push(ReportedPoint {
            name: metric.name.clone(),
            unit: unit.clone(),
            kind,
            at,
            value,
            count,
            service: service.cloned(),
            attributes: attributes(list),
        });
    };
    if let Some(gauge) = &metric.gauge {
        for point in &gauge.data_points {
            let value = double(point.as_double.as_ref()).or(point.as_int.map(|value| value as f64));
            keep(
                sorted,
                PointKind::Gauge,
                point.time_unix_nano,
                value,
                None,
                &point.attributes,
            );
        }
    }
    if let Some(sum) = &metric.sum {
        if delta(sum.aggregation_temporality.as_ref()) {
            for point in &sum.data_points {
                let value =
                    double(point.as_double.as_ref()).or(point.as_int.map(|value| value as f64));
                keep(
                    sorted,
                    PointKind::Sum,
                    point.time_unix_nano,
                    value,
                    None,
                    &point.attributes,
                );
            }
        } else {
            sorted.reject(
                sum.data_points.len(),
                "sums are kept with delta temporality only",
            );
        }
    }
    if let Some(histogram) = &metric.histogram {
        if delta(histogram.aggregation_temporality.as_ref()) {
            for point in &histogram.data_points {
                keep(
                    sorted,
                    PointKind::Histogram,
                    point.time_unix_nano,
                    double(point.sum.as_ref()),
                    point.count,
                    &point.attributes,
                );
            }
        } else {
            sorted.reject(
                histogram.data_points.len(),
                "histograms are kept with delta temporality only",
            );
        }
    }
}

/// The event an export becomes: from `agent`, with an id that derives from
/// what it holds.
pub fn envelope(
    agent: Uuid,
    project: ProjectId,
    points: Vec<ReportedPoint>,
    now: DateTime<Utc>,
) -> EventEnvelope {
    let data = serde_json::to_value(PointsReported {
        project_id: project,
        points,
    })
    .expect("points serialize");
    let mut digest = Sha256::new();
    digest.update(agent.as_bytes());
    digest.update(data.to_string().as_bytes());
    let bytes: [u8; 16] = digest.finalize()[..16].try_into().expect("16 bytes");
    let id = uuid::Builder::from_random_bytes(bytes).into_uuid();
    let mut envelope =
        EventEnvelope::new(0, TELEMETRY_POINTS_REPORTED, "agent", agent, 0, now, data);
    envelope.id = id.to_string();
    envelope.source = format!("{AGENT_SOURCE_PREFIX}{agent}");
    envelope
}

/// Records an export from `caller` and answers OTLP's
/// `ExportMetricsServiceResponse`.
pub async fn receive(
    pipeline: &Pipeline,
    caller: &Caller,
    request: &ExportRequest,
) -> Result<Value, AnalyticsError> {
    if caller.claims.kind != TokenKind::Agent {
        return Err(AnalyticsError::Forbidden(
            "only an agent sends OpenTelemetry points".to_owned(),
        ));
    }
    let (Some(agent), Some(project)) = (caller.claims.subject_id(), caller.scope.project()) else {
        return Err(AnalyticsError::Unauthenticated(
            "an agent token names its agent and project".to_owned(),
        ));
    };
    let now = Utc::now();
    let sorted = sort(request, now)?;
    if !sorted.points.is_empty() {
        pipeline
            .apply(
                envelope(agent, project, sorted.points, now),
                Trust::Reported,
            )
            .await
            .map_err(|error| AnalyticsError::Database(error.0))?;
    }
    Ok(match sorted.reason {
        None => json!({}),
        Some(reason) => json!({
            "partialSuccess": {
                "rejectedDataPoints": sorted.rejected.to_string(),
                "errorMessage": reason,
            }
        }),
    })
}

/// Deletes the points, and their raw events, older than `retention` before
/// `now`. Returns how many points went.
pub async fn prune(
    pool: &PgPool,
    retention: std::time::Duration,
    now: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    let before = now - Duration::from_std(retention).unwrap_or(Duration::MAX);
    let mut transaction = db::begin_change(pool, "points.prune", None).await?;
    let pruned = sqlx::query("DELETE FROM fact_point WHERE at < $1")
        .bind(before)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    sqlx::query("DELETE FROM raw_events WHERE event_type = $1 AND time < $2")
        .bind(TELEMETRY_POINTS_REPORTED)
        .bind(before)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(pruned)
}

/// Prunes every hour until `shutdown` turns `true`.
pub async fn maintain(
    pool: PgPool,
    retention: std::time::Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        match prune(&pool, retention, Utc::now()).await {
            Ok(0) => {}
            Ok(pruned) => tracing::debug!(pruned, "pruned OpenTelemetry points"),
            Err(error) => tracing::warn!(%error, "pruning OpenTelemetry points failed; retrying"),
        }
        tokio::select! {
            () = tokio::time::sleep(std::time::Duration::from_secs(60 * 60)) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}
