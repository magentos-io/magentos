//! The analytics service's API: metrics asked by dimensions over time, the
//! catalog of metrics, and estimates.
//!
//! Callers never write SQL: a [`MetricQuery`] names metrics, the dimensions to
//! group by, filters on dimensions, and a time range, and the service
//! compiles it against the metric definitions it knows, within the caller's
//! organisation or project only.

use std::{collections::BTreeMap, fmt};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, de};

use uuid::Uuid;

use crate::{AgentId, ProjectId, RepositoryId, TaskId, ValidationError};

/// Most metrics one query asks for.
pub const MAX_QUERY_METRICS: usize = 10;
/// Most dimensions one query groups by, besides time.
pub const MAX_QUERY_GROUP_BY: usize = 3;
/// Most filters one query applies.
pub const MAX_QUERY_FILTERS: usize = 20;
/// Most values one `in` filter lists.
pub const MAX_FILTER_VALUES: usize = 100;
/// Most rows one query returns.
pub const MAX_QUERY_ROWS: u32 = 10_000;
/// Rows a query returns when it asks for no limit.
pub const DEFAULT_QUERY_ROWS: u32 = 1_000;
/// Longest metric or dimension name.
const MAX_NAME_LENGTH: usize = 128;

/// Name of a metric or a dimension: lower-case segments of letters, digits,
/// and `_`, joined by `.`, such as `attempt.success_rate` or `repository`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AnalyticsName(String);

impl AnalyticsName {
    /// Validates `name`.
    pub fn new(name: impl Into<String>) -> Result<Self, ValidationError> {
        let name = name.into();
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME_LENGTH
            && name.split('.').all(|segment| {
                segment
                    .chars()
                    .next()
                    .is_some_and(|first| first.is_ascii_lowercase())
                    && segment.chars().all(|character| {
                        character.is_ascii_lowercase()
                            || character.is_ascii_digit()
                            || character == '_'
                    })
            });
        if !valid {
            return Err(ValidationError::InvalidAnalyticsName);
        }
        Ok(Self(name))
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AnalyticsName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AnalyticsName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

/// How finely time is bucketed.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum TimeGrain {
    /// One bucket per hour.
    Hour,
    /// One bucket per day, in UTC.
    Day,
    /// One bucket per ISO week, starting on Monday, in UTC.
    Week,
    /// One bucket per month, in UTC.
    Month,
}

/// The time a query covers: `[from, to)`, bucketed by `grain`, or as one
/// bucket when `grain` is absent.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TimeRange {
    /// First instant covered.
    pub from: DateTime<Utc>,
    /// First instant no longer covered.
    pub to: DateTime<Utc>,
    /// Bucket size; absent for one value over the whole range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub grain: Option<TimeGrain>,
}

/// How a filter compares a dimension with its values.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum FilterOp {
    /// Equal to the one value.
    Eq,
    /// Different from the one value.
    Ne,
    /// Equal to one of the values.
    In,
}

/// Keeps the facts whose `dimension` compares with `values` by `op`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Filter {
    /// The dimension compared.
    pub dimension: AnalyticsName,
    /// The comparison.
    pub op: FilterOp,
    /// One value for `eq` and `ne`, one or more for `in`.
    pub values: Vec<String>,
}

/// `POST /analytics/v1/query`: metrics grouped by dimensions over time.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MetricQuery {
    /// The metrics, one column each.
    pub metrics: Vec<AnalyticsName>,
    /// The dimensions to group by, one column each; every metric must
    /// support them.
    #[serde(default)]
    pub group_by: Vec<AnalyticsName>,
    /// Filters, all of which a fact must pass.
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// The time covered.
    pub time: TimeRange,
    /// Most rows returned, [`DEFAULT_QUERY_ROWS`] by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub limit: Option<u32>,
}

/// Verifies a query's shape, before the service checks its names against the
/// definitions, and returns its row limit.
pub fn validate_metric_query(query: &MetricQuery) -> Result<u32, ValidationError> {
    if query.metrics.is_empty() || query.metrics.len() > MAX_QUERY_METRICS {
        return Err(ValidationError::InvalidMetricCount);
    }
    if query.group_by.len() > MAX_QUERY_GROUP_BY {
        return Err(ValidationError::TooManyGroupings);
    }
    if query.filters.len() > MAX_QUERY_FILTERS {
        return Err(ValidationError::TooManyFilters);
    }
    for filter in &query.filters {
        let count = filter.values.len();
        let fits = match filter.op {
            FilterOp::Eq | FilterOp::Ne => count == 1,
            FilterOp::In => (1..=MAX_FILTER_VALUES).contains(&count),
        };
        if !fits {
            return Err(ValidationError::InvalidFilterValues);
        }
    }
    if query.time.from >= query.time.to {
        return Err(ValidationError::InvalidTimeRange);
    }
    if query.limit == Some(0) {
        return Err(ValidationError::InvalidListLimit);
    }
    Ok(query
        .limit
        .unwrap_or(DEFAULT_QUERY_ROWS)
        .min(MAX_QUERY_ROWS))
}

/// What a result column holds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ColumnKind {
    /// The start of a time bucket.
    Time,
    /// A dimension's value.
    Dimension,
    /// A metric's value.
    Metric,
}

/// One column of a [`MetricResult`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Column {
    /// `time`, a dimension's name, or a metric's name.
    pub name: String,
    /// What it holds.
    pub kind: ColumnKind,
    /// The unit of a metric, such as `seconds` or `ratio`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub unit: Option<String>,
}

/// The answer to a [`MetricQuery`]: a table.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MetricResult {
    /// The columns: time when bucketed, then the dimensions grouped by, then
    /// the metrics.
    pub columns: Vec<Column>,
    /// One row per bucket and group, a value per column: an RFC 3339 string
    /// for time, a string for a dimension, a number or `null` for a metric.
    pub rows: Vec<Vec<serde_json::Value>>,
    /// Whether rows past the limit were left out.
    pub truncated: bool,
    /// Freshness of the facts the answer reads.
    pub freshness: Freshness,
}

/// How current an answer is.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Freshness {
    /// Time of the newest event applied.
    pub as_of: Option<DateTime<Utc>>,
    /// Seconds between that event being recorded and it being applied, for
    /// the last event applied: how far ingestion runs behind.
    pub lag_seconds: Option<f64>,
}

/// How a metric aggregates its facts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum MetricKind {
    /// One aggregate of one measure: a count, a sum, an average.
    Simple,
    /// One measure divided by another.
    Ratio,
    /// A percentile of a measure's values.
    Percentile,
    /// A level sampled over time, such as tasks waiting: summed across
    /// what is not grouped at each sample, then aggregated over the samples
    /// in a bucket.
    Gauge,
}

/// A metric as the catalog describes it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MetricDescriptor {
    /// Its name.
    pub name: AnalyticsName,
    /// How it aggregates.
    pub kind: MetricKind,
    /// Its unit, such as `count`, `seconds`, or `ratio`.
    pub unit: String,
    /// What it measures.
    pub description: String,
    /// The dimensions it can be grouped and filtered by.
    pub dimensions: Vec<AnalyticsName>,
}

/// `GET /analytics/v1/metrics`: every metric a query may name.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MetricCatalog {
    /// The metrics, by name.
    pub metrics: Vec<MetricDescriptor>,
}

/// How much a fact may be believed.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub enum Trust {
    /// The control plane witnessed it: decisions may rely on it.
    Observed,
    /// A runner or another sender said so: for display and cost only.
    Reported,
}

/// A runner reports how long a phase of an attempt took.
pub const ATTEMPT_PHASE_REPORTED: &str = "io.magentos.attempt.phase_reported.v1";
/// A runner reports a check it ran on an attempt's result.
pub const ATTEMPT_CHECK_REPORTED: &str = "io.magentos.attempt.check_reported.v1";
/// A runner reports the model tokens an attempt used.
pub const ATTEMPT_USAGE_REPORTED: &str = "io.magentos.attempt.usage_reported.v1";
/// A runner reports that a phase of an attempt started.
pub const ATTEMPT_PHASE_STARTED: &str = "io.magentos.attempt.phase_started.v1";

/// Most reports one request carries.
pub const MAX_REPORTED_EVENTS: usize = 100;
/// Longest check or model name.
pub const MAX_REPORTED_NAME: usize = 128;

/// A stage of an attempt, as a runner lives it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum AttemptPhase {
    /// Getting the repository: a clone or a fetch.
    Clone,
    /// Making the workspace ready: a worktree, a container, dependencies.
    Prepare,
    /// The harness working on the task.
    Harness,
    /// The local checks of `.magentos.toml`.
    Checks,
    /// Pushing the result.
    Push,
}

/// How long a phase of an attempt took: the payload of
/// [`ATTEMPT_PHASE_REPORTED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PhaseReported {
    /// The task worked on.
    pub task_id: TaskId,
    /// The lease the attempt holds.
    pub lease_epoch: i64,
    /// Which phase.
    pub phase: AttemptPhase,
    /// When it started.
    pub started_at: DateTime<Utc>,
    /// When it ended.
    pub ended_at: DateTime<Utc>,
    /// Whether it did what it was for.
    pub succeeded: bool,
}

/// A phase of an attempt starts, so that it shows while it runs: the payload
/// of [`ATTEMPT_PHASE_STARTED`]. Its [`PhaseReported`] follows when it ends.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PhaseStarted {
    /// The task worked on.
    pub task_id: TaskId,
    /// The lease the attempt holds.
    pub lease_epoch: i64,
    /// Which phase.
    pub phase: AttemptPhase,
    /// When it started.
    pub started_at: DateTime<Utc>,
}

/// A check run on an attempt's result: the payload of
/// [`ATTEMPT_CHECK_REPORTED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CheckReported {
    /// The task worked on.
    pub task_id: TaskId,
    /// The lease the attempt holds.
    pub lease_epoch: i64,
    /// The check's name in `.magentos.toml`.
    pub name: String,
    /// When it started.
    pub started_at: DateTime<Utc>,
    /// When it ended.
    pub ended_at: DateTime<Utc>,
    /// Whether it passed.
    pub passed: bool,
}

/// Model tokens an attempt used, since its previous usage report: the
/// payload of [`ATTEMPT_USAGE_REPORTED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UsageReported {
    /// The task worked on.
    pub task_id: TaskId,
    /// The lease the attempt holds.
    pub lease_epoch: i64,
    /// The model, as the harness names it, such as `claude-opus-5-5`.
    pub model: String,
    /// Tokens read, besides those read from the cache.
    #[cfg_attr(test, ts(type = "number"))]
    pub input_tokens: u64,
    /// Tokens written.
    #[cfg_attr(test, ts(type = "number"))]
    pub output_tokens: u64,
    /// Tokens read from the prompt cache.
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub cache_read_tokens: u64,
    /// Tokens written to the prompt cache.
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub cache_write_tokens: u64,
    /// When the harness reported them.
    pub at: DateTime<Utc>,
}

/// One thing a runner reports.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Report {
    /// A phase of the attempt.
    Phase(PhaseReported),
    /// A phase of the attempt started; analytics older than this report
    /// refuse the whole request, so runners send it on its own.
    PhaseStarted(PhaseStarted),
    /// A check run.
    Check(CheckReported),
    /// Model tokens used.
    Usage(UsageReported),
}

impl Report {
    /// The event type it becomes.
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Phase(_) => ATTEMPT_PHASE_REPORTED,
            Self::PhaseStarted(_) => ATTEMPT_PHASE_STARTED,
            Self::Check(_) => ATTEMPT_CHECK_REPORTED,
            Self::Usage(_) => ATTEMPT_USAGE_REPORTED,
        }
    }

    /// The task and lease it is about.
    pub fn attempt(&self) -> (TaskId, i64) {
        match self {
            Self::Phase(phase) => (phase.task_id, phase.lease_epoch),
            Self::PhaseStarted(phase) => (phase.task_id, phase.lease_epoch),
            Self::Check(check) => (check.task_id, check.lease_epoch),
            Self::Usage(usage) => (usage.task_id, usage.lease_epoch),
        }
    }

    /// When it started and ended; a usage report is an instant.
    pub fn window(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        match self {
            Self::Phase(phase) => (phase.started_at, phase.ended_at),
            Self::PhaseStarted(phase) => (phase.started_at, phase.started_at),
            Self::Check(check) => (check.started_at, check.ended_at),
            Self::Usage(usage) => (usage.at, usage.at),
        }
    }

    /// Its payload, as the event's `data`.
    pub fn data(&self) -> serde_json::Value {
        match self {
            Self::Phase(phase) => serde_json::to_value(phase),
            Self::PhaseStarted(phase) => serde_json::to_value(phase),
            Self::Check(check) => serde_json::to_value(check),
            Self::Usage(usage) => serde_json::to_value(usage),
        }
        .expect("reports always serialize")
    }
}

/// A report and the id its sender gave it, which makes sending it again
/// harmless.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportedEvent {
    /// Chosen by the sender, unique among its reports.
    pub id: Uuid,
    /// What is reported.
    #[serde(flatten)]
    pub report: Report,
}

/// `POST /analytics/v1/events`: what an agent's runner reports.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(deny_unknown_fields)]
pub struct ReportEventsRequest {
    /// The reports, 1 to [`MAX_REPORTED_EVENTS`].
    pub events: Vec<ReportedEvent>,
}

/// Verifies a request's shape, before the service checks each report against
/// what it knows of the attempt.
pub fn validate_report_events(request: &ReportEventsRequest) -> Result<(), ValidationError> {
    if request.events.is_empty() || request.events.len() > MAX_REPORTED_EVENTS {
        return Err(ValidationError::InvalidReportCount);
    }
    let named = |name: &str| !name.trim().is_empty() && name.chars().count() <= MAX_REPORTED_NAME;
    for event in &request.events {
        let (started, ended) = event.report.window();
        if ended < started {
            return Err(ValidationError::InvalidReportWindow);
        }
        let name_fits = match &event.report {
            Report::Phase(_) | Report::PhaseStarted(_) => true,
            Report::Check(check) => named(&check.name),
            Report::Usage(usage) => named(&usage.model),
        };
        if !name_fits {
            return Err(ValidationError::InvalidReportName);
        }
    }
    Ok(())
}

/// What became of one report.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum ReportOutcome {
    /// Recorded.
    Accepted,
    /// Already recorded under this id.
    Duplicate,
    /// Not recorded, ever: see the reason.
    Refused,
    /// Not recorded yet: the attempt is not known yet; send it again later.
    Retry,
}

/// The fate of one report, by its id.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportedEventResult {
    /// The report's id.
    pub id: Uuid,
    /// What became of it.
    pub outcome: ReportOutcome,
    /// Why it was refused or put off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The answer to a [`ReportEventsRequest`], one result per report, in order.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportEventsResponse {
    /// The results.
    pub results: Vec<ReportedEventResult>,
}

/// Highest price per million tokens accepted, a guard against typos.
pub const MAX_PRICE_PER_MTOK: f64 = 100_000.0;

/// What a model's tokens cost from a moment on, in US dollars per million
/// tokens: the body of `POST /analytics/v1/prices`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(deny_unknown_fields)]
pub struct PriceDefinition {
    /// The model, as harnesses report it, such as `claude-opus-5-5`.
    pub model: String,
    /// From when the price applies; usage before it keeps its earlier price.
    pub valid_from: DateTime<Utc>,
    /// Per million tokens read, besides cache reads.
    pub input_per_mtok: f64,
    /// Per million tokens written.
    pub output_per_mtok: f64,
    /// Per million tokens read from the prompt cache.
    pub cache_read_per_mtok: f64,
    /// Per million tokens written to the prompt cache.
    pub cache_write_per_mtok: f64,
}

/// Verifies a price before it is recorded.
pub fn validate_price(price: &PriceDefinition) -> Result<(), ValidationError> {
    let model = price.model.trim();
    if model.is_empty() || model != price.model || model.chars().count() > MAX_REPORTED_NAME {
        return Err(ValidationError::InvalidPriceModel);
    }
    let amounts = [
        price.input_per_mtok,
        price.output_per_mtok,
        price.cache_read_per_mtok,
        price.cache_write_per_mtok,
    ];
    if amounts
        .iter()
        .any(|amount| !amount.is_finite() || *amount < 0.0 || *amount > MAX_PRICE_PER_MTOK)
    {
        return Err(ValidationError::InvalidPrice);
    }
    Ok(())
}

/// Where a price comes from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum PriceOrigin {
    /// Shipped with the analytics service: list prices.
    BuiltIn,
    /// Defined through the API, such as a negotiated rate; wins over a
    /// built-in price from the same moment.
    Defined,
}

/// A recorded price.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Price {
    /// Its id, which each costed usage names.
    pub id: Uuid,
    /// Where it comes from.
    pub origin: PriceOrigin,
    /// What it says.
    #[serde(flatten)]
    pub definition: PriceDefinition,
}

/// `GET /analytics/v1/prices`: every price, by model, then from when.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PriceList {
    /// The prices.
    pub prices: Vec<Price>,
}

/// How a simple metric aggregates.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum MetricAggregate {
    /// How many facts, or how many with `column` set.
    Count,
    /// The sum of `column`.
    Sum,
    /// The mean of `column`.
    Avg,
    /// The least `column`.
    Min,
    /// The greatest `column`.
    Max,
}

/// What a metric computes from the facts it keeps.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MetricMeasure {
    /// One aggregate of `column`; `count` needs none.
    Simple {
        /// Which.
        aggregate: MetricAggregate,
        /// Of what.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<String>,
    },
    /// The share of the facts that also pass `numerator`.
    Ratio {
        /// What the counted facts pass besides the metric's filters.
        numerator: Vec<Filter>,
    },
    /// A percentile of `column`, between 0 and 1 exclusive.
    Percentile {
        /// Of what.
        column: String,
        /// Which, such as 0.9.
        percentile: f64,
    },
    /// A level sampled every hour, aggregated over a bucket by `over_time`.
    Gauge {
        /// The level.
        column: String,
        /// `avg`, `min`, or `max`.
        over_time: MetricAggregate,
    },
}

/// A metric, as `metrics.toml` and `POST /analytics/v1/metrics` write it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MetricSpec {
    /// Its name, such as `attempt.expired`.
    pub name: AnalyticsName,
    /// What it measures, for people.
    pub description: String,
    /// Its unit, such as `count`, `seconds`, or `ratio`.
    pub unit: String,
    /// The source it reads, such as `attempts`.
    pub source: String,
    /// The time column of the source it is bucketed and ranged by.
    pub time: String,
    /// What a fact passes to count, besides the query's filters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    /// How it aggregates.
    #[serde(flatten)]
    pub measure: MetricMeasure,
}

/// `POST /analytics/v1/metrics`: a metric for the whole deployment, or for
/// one project only.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DefineMetricRequest {
    /// The metric.
    #[serde(flatten)]
    pub spec: MetricSpec,
    /// The one project that sees it; none for every caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
}

/// A metric defined through the API, at its latest version.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DefinedMetric {
    /// The metric.
    #[serde(flatten)]
    pub spec: MetricSpec,
    /// The one project that sees it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// 1 for its first definition, then one more per change.
    pub version: u32,
    /// Who defined this version, as a resource name.
    pub defined_by: String,
    /// When.
    pub defined_at: DateTime<Utc>,
}

/// The analytics service's events, as CloudEvents `source`.
pub const ANALYTICS_EVENT_SOURCE: &str = "/io.magentos/analytics";
/// An alert rule's condition started to hold.
pub const ALERT_FIRED: &str = "io.magentos.analytics.alert.fired.v1";
/// An alert rule's condition stopped holding.
pub const ALERT_RESOLVED: &str = "io.magentos.analytics.alert.resolved.v1";
/// A service level objective burns its error budget too fast.
pub const SLO_BREACHED: &str = "io.magentos.analytics.slo.breached.v1";
/// A project's estimates were computed again from newer facts.
pub const ESTIMATES_UPDATED: &str = "io.magentos.analytics.estimates.updated.v1";

/// Longest window an alert rule reads: 30 days.
pub const MAX_ALERT_WINDOW_MINUTES: u32 = 30 * 24 * 60;

/// When an alert fires.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AlertCondition {
    /// The metric over the window goes above `above`, or below `below`.
    Threshold {
        /// The metric.
        metric: AnalyticsName,
        /// Fires above this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        above: Option<f64>,
        /// Fires below this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        below: Option<f64>,
    },
    /// A service level objective: the share of good facts, a ratio metric,
    /// should stay at or above `objective`. Fires when the error budget
    /// burns at `factor` times the sustainable rate, over the window and
    /// over its last twelfth both, so a spike that is over does not fire.
    BurnRate {
        /// The ratio metric of good facts, such as `attempt.success_rate`.
        metric: AnalyticsName,
        /// The objective, such as 0.95.
        objective: f64,
        /// How many times the sustainable rate, such as 14.4.
        factor: f64,
    },
    /// The metric over the window moves by `change`, relative, from its value
    /// over the `baseline_days` before the window: 0.5 fires on a rise of
    /// half or more, -0.5 on a fall of half or more.
    Baseline {
        /// The metric.
        metric: AnalyticsName,
        /// How many days before the window the baseline reads.
        baseline_days: u32,
        /// The relative change that fires.
        change: f64,
    },
}

impl AlertCondition {
    /// The metric it reads.
    pub fn metric(&self) -> &AnalyticsName {
        match self {
            Self::Threshold { metric, .. }
            | Self::BurnRate { metric, .. }
            | Self::Baseline { metric, .. } => metric,
        }
    }
}

/// An alert rule, as `POST /analytics/v1/alerts` takes it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AlertRuleSpec {
    /// Its name, such as `attempts.failing`.
    pub name: AnalyticsName,
    /// What it watches, for people.
    pub description: String,
    /// When it fires.
    pub condition: AlertCondition,
    /// What a fact passes to count, besides the metric's own filters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    /// How far back from now the metric is read, in minutes.
    pub window_minutes: u32,
    /// The one project it watches; every project the metric covers without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
}

/// Verifies a rule's shape; the service checks its metric and filters.
pub fn validate_alert_rule(rule: &AlertRuleSpec) -> Result<(), ValidationError> {
    if !(5..=MAX_ALERT_WINDOW_MINUTES).contains(&rule.window_minutes) {
        return Err(ValidationError::InvalidAlertWindow);
    }
    let finite = |value: f64| value.is_finite();
    match &rule.condition {
        AlertCondition::Threshold { above, below, .. } => {
            if above.is_none() && below.is_none() {
                return Err(ValidationError::InvalidAlertCondition(
                    "a threshold needs above, below, or both",
                ));
            }
            if above.is_some_and(|value| !finite(value))
                || below.is_some_and(|value| !finite(value))
            {
                return Err(ValidationError::InvalidAlertCondition(
                    "thresholds are numbers",
                ));
            }
        }
        AlertCondition::BurnRate {
            objective, factor, ..
        } => {
            if !(finite(*objective) && *objective > 0.0 && *objective < 1.0) {
                return Err(ValidationError::InvalidAlertCondition(
                    "an objective is between 0 and 1, both excluded",
                ));
            }
            if !(finite(*factor) && *factor > 0.0) {
                return Err(ValidationError::InvalidAlertCondition(
                    "a burn factor is above 0",
                ));
            }
            if rule.window_minutes < 60 {
                return Err(ValidationError::InvalidAlertCondition(
                    "a burn rate reads a window of an hour or more",
                ));
            }
        }
        AlertCondition::Baseline {
            baseline_days,
            change,
            ..
        } => {
            if !(1..=90).contains(baseline_days) {
                return Err(ValidationError::InvalidAlertCondition(
                    "baseline_days is 1 to 90",
                ));
            }
            if !(finite(*change) && *change != 0.0) {
                return Err(ValidationError::InvalidAlertCondition(
                    "a change is a number other than 0",
                ));
            }
        }
    }
    if rule.filters.len() > MAX_QUERY_FILTERS {
        return Err(ValidationError::TooManyFilters);
    }
    Ok(())
}

/// Where an alert rule stands.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AlertState {
    /// Whether its condition holds.
    pub firing: bool,
    /// Since when it fires, or last resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
    /// The metric's value at the last evaluation; none when nothing was
    /// measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// When it was last evaluated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_at: Option<DateTime<Utc>>,
}

/// A rule at its latest version, and where it stands.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AlertRule {
    /// The rule.
    #[serde(flatten)]
    pub spec: AlertRuleSpec,
    /// 1 for its first definition, then one more per change.
    pub version: u32,
    /// Who defined this version, as a resource name.
    pub defined_by: String,
    /// When.
    pub defined_at: DateTime<Utc>,
    /// Where it stands.
    pub state: AlertState,
}

/// `GET /analytics/v1/alerts`: the rules the caller may see.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AlertList {
    /// By name.
    pub rules: Vec<AlertRule>,
}

/// The payload of [`ALERT_FIRED`] and [`ALERT_RESOLVED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AlertChanged {
    /// The rule.
    pub rule: AnalyticsName,
    /// Its version.
    pub version: u32,
    /// The one project it watches, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// The metric it reads.
    pub metric: AnalyticsName,
    /// The metric's value; none when nothing was measured.
    pub value: Option<f64>,
    /// The window read.
    pub from: DateTime<Utc>,
    /// Its end.
    pub to: DateTime<Utc>,
    /// Why, for people.
    pub summary: String,
}

/// The payload of [`SLO_BREACHED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SloBreached {
    /// The rule.
    pub rule: AnalyticsName,
    /// Its version.
    pub version: u32,
    /// The one project it watches, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// The share of good facts the objective asks for.
    pub objective: f64,
    /// The share measured over the window.
    pub good_ratio: f64,
    /// How fast the error budget burns, over the window: 1 spends it
    /// exactly by the window's end.
    pub burn_rate: f64,
    /// The same over the window's last twelfth.
    pub short_burn_rate: f64,
    /// The window read.
    pub from: DateTime<Utc>,
    /// Its end.
    pub to: DateTime<Utc>,
}

/// The payload of [`ESTIMATES_UPDATED`]: a project's estimates, computed
/// again because newer attempts ended.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EstimatesUpdated {
    /// The project.
    pub project_id: ProjectId,
    /// Its estimates that rest on observed facts.
    pub estimates: Vec<Estimate>,
}

/// An estimate analytics can give.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub enum EstimateName {
    /// Seconds from a claim to the end of its attempt: log-normal, from
    /// observed facts.
    AttemptDuration,
    /// Chance that an attempt ends with its change integrated: a Beta
    /// posterior, from observed facts.
    AttemptSuccess,
    /// US dollars of model tokens an attempt uses: empirical, from reported
    /// usage. For display and budgets, never for placement.
    AttemptCost,
}

/// Whose facts an estimate is drawn from, narrowest first.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub enum EstimateLevel {
    /// One agent's attempts on one repository.
    AgentRepository,
    /// Every attempt on the repository.
    Repository,
    /// Every attempt in the project.
    Project,
    /// Every attempt the caller may read.
    All,
}

/// `GET /analytics/v1/estimates/{name}`: what to estimate for. The estimate
/// falls back from the narrowest scope these allow to wider ones until it
/// has enough samples.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(deny_unknown_fields)]
pub struct EstimateQuery {
    /// The project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// The repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<RepositoryId>,
    /// The agent, with the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
}

/// The shape of an estimate, so a caller can sample from it rather than
/// trust one value.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "family", rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub enum Distribution {
    /// `ln(x)` is normal with mean `mu` and standard deviation `sigma`; the
    /// median is `exp(mu)`.
    LogNormal {
        /// Mean of the logarithm.
        mu: f64,
        /// Standard deviation of the logarithm.
        sigma: f64,
    },
    /// A probability with mean `alpha / (alpha + beta)`.
    Beta {
        /// Successes, weighted, plus one.
        alpha: f64,
        /// Failures, weighted, plus one.
        beta: f64,
    },
    /// The samples' own spread.
    Empirical {
        /// Their weighted mean.
        mean: f64,
        /// 10th percentile.
        p10: f64,
        /// Median.
        p50: f64,
        /// 90th percentile.
        p90: f64,
    },
}

/// An estimate and what it rests on.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Estimate {
    /// What it estimates.
    pub name: EstimateName,
    /// Whose facts it was drawn from.
    pub level: EstimateLevel,
    /// Its distribution; `None` when no fact at all supports it.
    pub distribution: Option<Distribution>,
    /// Facts it rests on.
    pub samples: u64,
    /// Those facts weighted by recency: a fact counts half as much every
    /// half-life.
    pub effective_samples: f64,
    /// The half-life, in days.
    pub half_life_days: f64,
    /// Whether it rests on facts the control plane observed, or on reports.
    pub trust: Trust,
    /// How current the facts are.
    pub freshness: Freshness,
}

/// How attempts fared under one loop.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LoopOutcome {
    /// The loop's name.
    pub name: String,
    /// Attempts that ended under it.
    #[cfg_attr(test, ts(type = "number"))]
    pub samples: u64,
    /// Successes, weighted by recency, plus one: the Beta of the chance an
    /// attempt is integrated.
    pub alpha: f64,
    /// Failures, weighted, plus one.
    pub beta: f64,
    /// Whether `samples` reaches what an estimate rests on; below it, the
    /// numbers are a prior to explore, not evidence to rank by.
    pub sufficient: bool,
}

/// `GET /analytics/v1/loops/recommend`: the loops with attempts at the
/// narrowest scope that has enough, best chance of success first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LoopRecommendations {
    /// Whose facts they were drawn from.
    pub level: EstimateLevel,
    /// The loops, most promising first.
    pub loops: Vec<LoopOutcome>,
    /// How current the facts are.
    pub freshness: Freshness,
}

/// OpenTelemetry metric points an agent sent to the OTLP receiver
/// (`POST /analytics/v1/otlp/v1/metrics`), as one event per export.
pub const TELEMETRY_POINTS_REPORTED: &str = "io.magentos.telemetry.points_reported.v1";
/// Most points one export may carry.
pub const MAX_EXPORT_POINTS: usize = 1_000;
/// Most attributes kept per point; the rest are dropped.
pub const MAX_POINT_ATTRIBUTES: usize = 16;
/// Longest attribute value kept, in characters; longer ones are cut.
pub const MAX_POINT_ATTRIBUTE_VALUE: usize = 256;

/// What an OpenTelemetry point measures.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    /// A value at a moment.
    Gauge,
    /// What was added since the previous point (delta temporality).
    Sum,
    /// A delta histogram: `value` is its sum and `count` its count.
    Histogram,
}

/// One OpenTelemetry point, as analytics keeps it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportedPoint {
    /// The instrument's name, such as `claude_code.token.usage`.
    pub name: String,
    /// Its unit, as the sender gave it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// What it measures.
    pub kind: PointKind,
    /// When.
    pub at: DateTime<Utc>,
    /// The value; a histogram's sum.
    pub value: f64,
    /// A histogram's count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The resource's `service.name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// The point's attributes, as text, at most [`MAX_POINT_ATTRIBUTES`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
}

/// The payload of [`TELEMETRY_POINTS_REPORTED`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PointsReported {
    /// The project of the agent that sent them.
    pub project_id: ProjectId,
    /// The points.
    pub points: Vec<ReportedPoint>,
}

/// Server-sent event of `GET /analytics/v1/live`, carrying a [`LiveSnapshot`].
pub const ANALYTICS_LIVE_EVENT: &str = "io.magentos.analytics.live.v1";
/// A running attempt whose lease was neither claimed nor renewed for this
/// long is silent: its runner may be gone.
pub const SILENT_ATTEMPT_SECONDS: i64 = 120;
/// Minutes of recent activity a [`LiveSnapshot`] carries.
pub const LIVE_RECENT_MINUTES: i64 = 15;
/// Most running attempts a [`LiveSnapshot`] lists; `running_total` counts
/// them all.
pub const MAX_LIVE_ATTEMPTS: usize = 200;
/// Most repositories a [`LiveSnapshot`] lists in its queue; `waiting_total`
/// counts every waiting task.
pub const MAX_LIVE_QUEUES: usize = 100;

/// An attempt running now: claimed and not ended.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveAttempt {
    /// The task worked on.
    pub task_id: TaskId,
    /// The lease the attempt holds.
    pub lease_epoch: i64,
    /// The task's project, once known.
    pub project_id: Option<ProjectId>,
    /// The task's repository, once known.
    pub repository_id: Option<RepositoryId>,
    /// The agent holding it.
    pub agent_id: Option<AgentId>,
    /// The agent's harness when it claimed.
    pub harness: Option<String>,
    /// The agent's model when it claimed.
    pub model: Option<String>,
    /// Which attempt of the task, from 1.
    pub attempt: Option<i32>,
    /// When it was claimed.
    pub claimed_at: DateTime<Utc>,
    /// When its lease was last renewed, if ever.
    pub last_renewed_at: Option<DateTime<Utc>>,
    /// Neither claimed nor renewed for [`SILENT_ATTEMPT_SECONDS`]: its
    /// runner may be gone.
    pub silent: bool,
    /// The phase its runner last said it started (reported).
    pub phase: Option<AttemptPhase>,
    /// When that phase started.
    pub phase_started_at: Option<DateTime<Utc>>,
    /// Model tokens reported so far, input and cache reads included.
    #[cfg_attr(test, ts(type = "number"))]
    pub input_tokens: u64,
    /// Model tokens written so far.
    #[cfg_attr(test, ts(type = "number"))]
    pub output_tokens: u64,
    /// What those tokens cost so far, in US dollars; none without a price.
    pub cost_usd: Option<f64>,
}

/// Tasks of a repository waiting for a claim now.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveQueue {
    /// The repository's project.
    pub project_id: ProjectId,
    /// The repository.
    pub repository_id: RepositoryId,
    /// How many wait.
    #[cfg_attr(test, ts(type = "number"))]
    pub waiting: u64,
    /// Since when the one waiting longest waits.
    pub oldest_since: DateTime<Utc>,
}

/// Runner slots, as their hosts last reported them (reported).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveSlots {
    /// Hosts that reported.
    #[cfg_attr(test, ts(type = "number"))]
    pub hosts: u64,
    /// Slots working on a task.
    #[cfg_attr(test, ts(type = "number"))]
    pub busy: u64,
    /// Slots free to claim.
    #[cfg_attr(test, ts(type = "number"))]
    pub idle: u64,
    /// Slots last reported busy past the end of their reservation: their
    /// host may be gone.
    #[cfg_attr(test, ts(type = "number"))]
    pub stale: u64,
}

/// What happened in one minute.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveMinute {
    /// The minute's start.
    pub minute: DateTime<Utc>,
    /// Attempts claimed.
    #[cfg_attr(test, ts(type = "number"))]
    pub claimed: u64,
    /// Attempts that ended, however.
    #[cfg_attr(test, ts(type = "number"))]
    pub ended: u64,
    /// Attempts whose change was integrated.
    #[cfg_attr(test, ts(type = "number"))]
    pub integrated: u64,
    /// What the model tokens reported in it cost, in US dollars.
    pub cost_usd: f64,
}

/// An alert rule firing now.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveAlert {
    /// The rule.
    pub rule: AnalyticsName,
    /// The one project it watches, if any.
    pub project_id: Option<ProjectId>,
    /// The metric it reads.
    pub metric: AnalyticsName,
    /// The metric's value at the last evaluation.
    pub value: Option<f64>,
    /// Since when it fires.
    pub since: Option<DateTime<Utc>>,
}

/// `GET /analytics/v1/live`: what is going on now, within the caller's
/// projects. The stream sends one when it opens, then another whenever it
/// changes.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LiveSnapshot {
    /// When it was taken.
    pub at: DateTime<Utc>,
    /// Attempts running, longest-running first, [`MAX_LIVE_ATTEMPTS`] at most.
    pub running: Vec<LiveAttempt>,
    /// Every attempt running.
    #[cfg_attr(test, ts(type = "number"))]
    pub running_total: u64,
    /// Repositories with tasks waiting, most waiting first,
    /// [`MAX_LIVE_QUEUES`] at most.
    pub queues: Vec<LiveQueue>,
    /// Every task waiting.
    #[cfg_attr(test, ts(type = "number"))]
    pub waiting_total: u64,
    /// Runner slots.
    pub slots: LiveSlots,
    /// The last [`LIVE_RECENT_MINUTES`] minutes, oldest first, every minute
    /// included.
    pub recent: Vec<LiveMinute>,
    /// Alert rules firing, by name.
    pub alerts: Vec<LiveAlert>,
    /// How current the facts are.
    pub freshness: Freshness,
}

/// The JSON Schema of the `data` of each event a runner reports, by event
/// type, as `docs/events/` publishes them.
#[cfg(feature = "schemars")]
pub fn reported_event_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![
        (ATTEMPT_PHASE_REPORTED, schemars::schema_for!(PhaseReported)),
        (ATTEMPT_PHASE_STARTED, schemars::schema_for!(PhaseStarted)),
        (ATTEMPT_CHECK_REPORTED, schemars::schema_for!(CheckReported)),
        (ATTEMPT_USAGE_REPORTED, schemars::schema_for!(UsageReported)),
        (
            TELEMETRY_POINTS_REPORTED,
            schemars::schema_for!(PointsReported),
        ),
    ]
}

/// The JSON Schema of the `data` of each event the analytics service
/// publishes, by event type, as `docs/events/` publishes them.
#[cfg(feature = "schemars")]
pub fn analytics_event_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![
        (ALERT_FIRED, schemars::schema_for!(AlertChanged)),
        (ALERT_RESOLVED, schemars::schema_for!(AlertChanged)),
        (SLO_BREACHED, schemars::schema_for!(SloBreached)),
        (ESTIMATES_UPDATED, schemars::schema_for!(EstimatesUpdated)),
    ]
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use serde_json::json;

    use super::*;

    fn name(value: &str) -> AnalyticsName {
        AnalyticsName::new(value).unwrap()
    }

    fn query() -> MetricQuery {
        let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap();
        MetricQuery {
            metrics: vec![name("attempt.success_rate")],
            group_by: vec![name("repository")],
            filters: vec![],
            time: TimeRange {
                from,
                to: from + Duration::days(7),
                grain: Some(TimeGrain::Day),
            },
            limit: None,
        }
    }

    #[test]
    fn names_are_dotted_lower_case_segments() {
        for valid in [
            "repository",
            "attempt.success_rate",
            "cost.usd_per_task",
            "a1.b2",
        ] {
            assert!(AnalyticsName::new(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "", "Attempt", "attempt.", ".x", "a..b", "1a", "a-b", "a b", "a;drop",
        ] {
            assert_eq!(
                AnalyticsName::new(invalid),
                Err(ValidationError::InvalidAnalyticsName),
                "{invalid}"
            );
        }
        assert!(serde_json::from_value::<AnalyticsName>(json!("x\"; --")).is_err());
    }

    #[test]
    fn a_query_is_bounded() {
        assert_eq!(validate_metric_query(&query()), Ok(DEFAULT_QUERY_ROWS));

        let mut none = query();
        none.metrics.clear();
        assert_eq!(
            validate_metric_query(&none),
            Err(ValidationError::InvalidMetricCount)
        );

        let mut wide = query();
        wide.group_by = vec![name("a"), name("b"), name("c"), name("d")];
        assert_eq!(
            validate_metric_query(&wide),
            Err(ValidationError::TooManyGroupings)
        );

        let mut backwards = query();
        backwards.time.to = backwards.time.from;
        assert_eq!(
            validate_metric_query(&backwards),
            Err(ValidationError::InvalidTimeRange)
        );

        let mut huge = query();
        huge.limit = Some(u32::MAX);
        assert_eq!(validate_metric_query(&huge), Ok(MAX_QUERY_ROWS));
    }

    #[test]
    fn a_filter_has_as_many_values_as_its_comparison_takes() {
        let mut filtered = query();
        filtered.filters = vec![Filter {
            dimension: name("agent"),
            op: FilterOp::Eq,
            values: vec!["a".to_owned(), "b".to_owned()],
        }];
        assert_eq!(
            validate_metric_query(&filtered),
            Err(ValidationError::InvalidFilterValues)
        );
        filtered.filters[0].op = FilterOp::In;
        assert!(validate_metric_query(&filtered).is_ok());
    }

    #[test]
    fn a_distribution_names_its_family() {
        assert_eq!(
            serde_json::to_value(Distribution::Beta {
                alpha: 3.0,
                beta: 1.0
            })
            .unwrap(),
            json!({"family": "beta", "alpha": 3.0, "beta": 1.0})
        );
    }

    fn report(report: serde_json::Value) -> ReportedEvent {
        serde_json::from_value(report).unwrap()
    }

    #[test]
    fn a_report_reads_by_its_type_and_must_be_sound() {
        let task = Uuid::new_v4();
        let phase = report(json!({
            "id": Uuid::new_v4(), "type": "phase", "task_id": task, "lease_epoch": 2,
            "phase": "clone", "started_at": "2026-11-01T10:00:00Z",
            "ended_at": "2026-11-01T10:00:09Z", "succeeded": true,
        }));
        assert_eq!(phase.report.event_type(), ATTEMPT_PHASE_REPORTED);
        assert_eq!(phase.report.attempt(), (TaskId(task), 2));
        let usage = report(json!({
            "id": Uuid::new_v4(), "type": "usage", "task_id": task, "lease_epoch": 2,
            "model": "claude-opus-5-5", "input_tokens": 1200, "output_tokens": 300,
            "at": "2026-11-01T10:05:00Z",
        }));
        assert_eq!(usage.report.data()["cache_read_tokens"], 0);
        let request = |events| ReportEventsRequest { events };
        assert!(validate_report_events(&request(vec![phase.clone(), usage])).is_ok());

        assert_eq!(
            validate_report_events(&request(Vec::new())),
            Err(ValidationError::InvalidReportCount)
        );
        assert_eq!(
            validate_report_events(&request(vec![phase; MAX_REPORTED_EVENTS + 1])),
            Err(ValidationError::InvalidReportCount)
        );
        let backwards = report(json!({
            "id": Uuid::new_v4(), "type": "check", "task_id": task, "lease_epoch": 2,
            "name": "test", "started_at": "2026-11-01T10:00:09Z",
            "ended_at": "2026-11-01T10:00:00Z", "passed": true,
        }));
        assert_eq!(
            validate_report_events(&request(vec![backwards])),
            Err(ValidationError::InvalidReportWindow)
        );
        let unnamed = report(json!({
            "id": Uuid::new_v4(), "type": "check", "task_id": task, "lease_epoch": 2,
            "name": " ", "started_at": "2026-11-01T10:00:00Z",
            "ended_at": "2026-11-01T10:00:09Z", "passed": false,
        }));
        assert_eq!(
            validate_report_events(&request(vec![unnamed])),
            Err(ValidationError::InvalidReportName)
        );
    }

    #[test]
    fn a_price_names_its_model_and_sane_amounts() {
        let price = |model: &str, input: f64| PriceDefinition {
            model: model.to_owned(),
            valid_from: Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap(),
            input_per_mtok: input,
            output_per_mtok: 20.0,
            cache_read_per_mtok: 0.2,
            cache_write_per_mtok: 5.0,
        };
        assert!(validate_price(&price("claude-opus-5-5", 4.0)).is_ok());
        assert!(validate_price(&price("free", 0.0)).is_ok());
        for model in ["", " claude", &"m".repeat(MAX_REPORTED_NAME + 1)] {
            assert_eq!(
                validate_price(&price(model, 4.0)),
                Err(ValidationError::InvalidPriceModel)
            );
        }
        for input in [-1.0, f64::NAN, f64::INFINITY, MAX_PRICE_PER_MTOK * 2.0] {
            assert_eq!(
                validate_price(&price("claude-opus-5-5", input)),
                Err(ValidationError::InvalidPrice)
            );
        }
    }

    #[test]
    fn an_alert_rule_reads_as_documented_and_is_checked() {
        let rule: AlertRuleSpec = serde_json::from_value(json!({
            "name": "attempts.slo", "description": "95% of attempts succeed.",
            "condition": {"kind": "burn_rate", "metric": "attempt.success_rate",
                          "objective": 0.95, "factor": 14.4},
            "window_minutes": 60,
        }))
        .unwrap();
        assert_eq!(rule.condition.metric().as_str(), "attempt.success_rate");
        assert_eq!(validate_alert_rule(&rule), Ok(()));

        let refused = |change: &dyn Fn(&mut AlertRuleSpec)| {
            let mut rule = rule.clone();
            change(&mut rule);
            validate_alert_rule(&rule).is_err()
        };
        assert!(refused(&|rule| rule.window_minutes = 4));
        assert!(refused(
            &|rule| rule.window_minutes = MAX_ALERT_WINDOW_MINUTES + 1
        ));
        assert!(
            refused(&|rule| rule.window_minutes = 30),
            "a burn rate reads an hour"
        );
        let condition = |condition: AlertCondition| {
            move |rule: &mut AlertRuleSpec| rule.condition = condition.clone()
        };
        let metric = rule.condition.metric().clone();
        assert!(refused(&condition(AlertCondition::BurnRate {
            metric: metric.clone(),
            objective: 1.0,
            factor: 2.0,
        })));
        assert!(refused(&condition(AlertCondition::Threshold {
            metric: metric.clone(),
            above: None,
            below: None,
        })));
        assert!(refused(&condition(AlertCondition::Threshold {
            metric: metric.clone(),
            above: Some(f64::NAN),
            below: None,
        })));
        assert!(refused(&condition(AlertCondition::Baseline {
            metric: metric.clone(),
            baseline_days: 0,
            change: 0.5,
        })));
        assert!(refused(&condition(AlertCondition::Baseline {
            metric,
            baseline_days: 7,
            change: 0.0,
        })));
    }
}
