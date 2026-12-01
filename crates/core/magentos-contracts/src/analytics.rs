//! The analytics service's API: metrics asked by dimensions over time, the
//! catalog of metrics, and estimates.
//!
//! Callers never write SQL: a [`MetricQuery`] names metrics, the dimensions to
//! group by, filters on dimensions, and a time range, and the service
//! compiles it against the metric definitions it knows, within the caller's
//! organisation or project only.

use std::fmt;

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
            Self::Check(_) => ATTEMPT_CHECK_REPORTED,
            Self::Usage(_) => ATTEMPT_USAGE_REPORTED,
        }
    }

    /// The task and lease it is about.
    pub fn attempt(&self) -> (TaskId, i64) {
        match self {
            Self::Phase(phase) => (phase.task_id, phase.lease_epoch),
            Self::Check(check) => (check.task_id, check.lease_epoch),
            Self::Usage(usage) => (usage.task_id, usage.lease_epoch),
        }
    }

    /// When it started and ended; a usage report is an instant.
    pub fn window(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        match self {
            Self::Phase(phase) => (phase.started_at, phase.ended_at),
            Self::Check(check) => (check.started_at, check.ended_at),
            Self::Usage(usage) => (usage.at, usage.at),
        }
    }

    /// Its payload, as the event's `data`.
    pub fn data(&self) -> serde_json::Value {
        match self {
            Self::Phase(phase) => serde_json::to_value(phase),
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
            Report::Phase(_) => true,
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

/// An estimate analytics can give.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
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

/// The JSON Schema of the `data` of each event a runner reports, by event
/// type, as `docs/events/` publishes them.
#[cfg(feature = "schemars")]
pub fn reported_event_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![
        (ATTEMPT_PHASE_REPORTED, schemars::schema_for!(PhaseReported)),
        (ATTEMPT_CHECK_REPORTED, schemars::schema_for!(CheckReported)),
        (ATTEMPT_USAGE_REPORTED, schemars::schema_for!(UsageReported)),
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
}
