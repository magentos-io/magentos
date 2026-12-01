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

use crate::{AgentId, ProjectId, RepositoryId, ValidationError};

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

/// The scope an estimate was made at: the narrowest one with enough samples.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum EstimateScope {
    /// One agent on one repository.
    AgentRepository,
    /// Every agent on one repository.
    Repository,
    /// Every repository of one project.
    Project,
    /// Every project.
    Global,
}

/// A distribution predicting a quantity.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "family", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Distribution {
    /// A positive quantity whose logarithm is normal, such as a duration.
    LogNormal {
        /// Mean of the logarithm.
        mu: f64,
        /// Standard deviation of the logarithm.
        sigma: f64,
    },
    /// A probability, such as a success rate.
    Beta {
        /// Successes plus the prior's.
        alpha: f64,
        /// Failures plus the prior's.
        beta: f64,
    },
}

/// An estimate of one quantity for one subject.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Estimate {
    /// The estimator, such as `attempt.duration`.
    pub estimator: AnalyticsName,
    /// The project asked about.
    pub project_id: ProjectId,
    /// The repository asked about, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub repository_id: Option<RepositoryId>,
    /// The agent asked about, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub agent_id: Option<AgentId>,
    /// The scope the samples came from, narrower ones having too few.
    pub scope: EstimateScope,
    /// The prediction.
    pub distribution: Distribution,
    /// The samples it rests on, after weighting recent ones more.
    pub samples: f64,
    /// Freshness of those samples.
    pub freshness: Freshness,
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
}
