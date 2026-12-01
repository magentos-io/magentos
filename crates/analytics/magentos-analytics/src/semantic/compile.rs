//! Turns a [`MetricQuery`] into one SQL statement over the query views.
//!
//! Every identifier in the SQL comes from the closed list of sources, and
//! every value a caller sends is a bound parameter. The caller's scope is
//! added to every subquery, before row-level security checks it again.

use chrono::{DateTime, TimeDelta, Utc};
use magentos_contracts::{
    AnalyticsName, Column, ColumnKind, Filter, FilterOp, MetricQuery, TimeGrain,
};
use thiserror::Error;
use uuid::Uuid;

use super::{
    definition::{Aggregate, Catalog, Measure, Metric},
    sources::Source,
};
use crate::auth::Scope;

/// Most time buckets one query covers.
pub const MAX_BUCKETS: i64 = 2_000;

/// A value bound to a placeholder.
#[derive(Clone, Debug, PartialEq)]
pub enum Bind {
    /// One text value.
    Text(String),
    /// Several, for `= ANY`.
    Texts(Vec<String>),
    /// An instant.
    Time(DateTime<Utc>),
    /// A number.
    Float(f64),
    /// A whole number.
    Integer(i64),
    /// An identifier.
    Uuid(Uuid),
}

/// A query ready to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    /// The statement, with `$1`… placeholders.
    pub sql: String,
    /// Their values, in order.
    pub binds: Vec<Bind>,
    /// The columns of each row: time, then dimensions, then metrics.
    pub columns: Vec<Column>,
}

/// Why a query cannot be compiled.
#[derive(Debug, Error, PartialEq)]
pub enum QueryError {
    /// No metric has this name.
    #[error("no metric is named {0}")]
    UnknownMetric(AnalyticsName),
    /// A metric cannot be cut by this dimension.
    #[error("metric {metric} has no dimension {dimension}")]
    UnknownDimension {
        /// The metric.
        metric: AnalyticsName,
        /// The dimension.
        dimension: AnalyticsName,
    },
    /// The range holds too many buckets of its grain.
    #[error(
        "the time range holds more than {MAX_BUCKETS} buckets; widen the grain or narrow the range"
    )]
    TooManyBuckets,
}

struct Builder {
    sql: String,
    binds: Vec<Bind>,
}

impl Builder {
    fn bind(&mut self, value: Bind) -> String {
        self.binds.push(value);
        format!("${}", self.binds.len())
    }
}

fn grain_name(grain: TimeGrain) -> &'static str {
    match grain {
        TimeGrain::Hour => "hour",
        TimeGrain::Day => "day",
        TimeGrain::Week => "week",
        TimeGrain::Month => "month",
    }
}

/// The shortest a bucket of `grain` lasts, so the count is never under.
fn shortest(grain: TimeGrain) -> TimeDelta {
    match grain {
        TimeGrain::Hour => TimeDelta::hours(1),
        TimeGrain::Day => TimeDelta::days(1),
        TimeGrain::Week => TimeDelta::weeks(1),
        TimeGrain::Month => TimeDelta::days(28),
    }
}

/// Compiles `query`, already checked by `validate_metric_query`, for a
/// caller limited to `scope`, returning at most `limit` rows plus one, which
/// tells that more exist.
pub fn compile(
    catalog: &Catalog,
    query: &MetricQuery,
    scope: Scope,
    limit: u32,
) -> Result<Compiled, QueryError> {
    if let Some(grain) = query.time.grain {
        let span = query.time.to - query.time.from;
        let step = shortest(grain);
        let buckets = span.num_seconds().div_euclid(step.num_seconds()) + 1;
        if buckets > MAX_BUCKETS {
            return Err(QueryError::TooManyBuckets);
        }
    }
    let metrics = query
        .metrics
        .iter()
        .map(|name| {
            catalog
                .get(name)
                .ok_or_else(|| QueryError::UnknownMetric(name.clone()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for metric in &metrics {
        let dimensions = query
            .group_by
            .iter()
            .chain(query.filters.iter().map(|filter| &filter.dimension));
        for dimension in dimensions {
            if metric.source.dimension(dimension.as_str()).is_none() {
                return Err(QueryError::UnknownDimension {
                    metric: metric.definition.name.clone(),
                    dimension: dimension.clone(),
                });
            }
        }
    }

    let mut builder = Builder {
        sql: String::new(),
        binds: Vec::new(),
    };
    let from = builder.bind(Bind::Time(query.time.from));
    let to = builder.bind(Bind::Time(query.time.to));
    let project = scope
        .project()
        .map(|project| builder.bind(Bind::Uuid(project.0)));

    let mut parts = Vec::new();
    for (index, metric) in metrics.iter().enumerate() {
        parts.push(subquery(
            &mut builder,
            index,
            metric,
            query,
            (&from, &to),
            project.as_deref(),
        ));
    }

    let grouped = usize::from(query.time.grain.is_some()) + query.group_by.len();
    let mut outer = Vec::new();
    if query.time.grain.is_some() {
        outer.push("bucket".to_owned());
    }
    outer.extend((0..query.group_by.len()).map(|index| format!("d{index}")));
    outer.extend(
        (0..metrics.len())
            .map(|index| format!("max(value) FILTER (WHERE metric = {index}) AS m{index}")),
    );
    let positions = (1..=grouped)
        .map(|position| position.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let limit = builder.bind(Bind::Integer(i64::from(limit) + 1));
    builder.sql = format!(
        "SELECT {}\nFROM (\n{}\n) facts{}\nLIMIT {limit}",
        outer.join(", "),
        parts.join("\nUNION ALL\n"),
        if grouped == 0 {
            String::new()
        } else {
            format!("\nGROUP BY {positions}\nORDER BY {positions}")
        },
    );

    let mut columns = Vec::new();
    if query.time.grain.is_some() {
        columns.push(Column {
            name: "time".to_owned(),
            kind: ColumnKind::Time,
            unit: None,
        });
    }
    columns.extend(query.group_by.iter().map(|dimension| Column {
        name: dimension.to_string(),
        kind: ColumnKind::Dimension,
        unit: None,
    }));
    columns.extend(metrics.iter().map(|metric| Column {
        name: metric.definition.name.to_string(),
        kind: ColumnKind::Metric,
        unit: Some(metric.definition.unit.clone()),
    }));
    Ok(Compiled {
        sql: builder.sql,
        binds: builder.binds,
        columns,
    })
}

fn subquery(
    builder: &mut Builder,
    index: usize,
    metric: &Metric,
    query: &MetricQuery,
    (from, to): (&str, &str),
    project: Option<&str>,
) -> String {
    let source = metric.source;
    let definition = &metric.definition;
    let time = format!("fact.{}", definition.time);

    let mut select = vec![format!("{index} AS metric")];
    if let Some(grain) = query.time.grain {
        select.push(format!(
            "date_trunc('{}', {time}, 'UTC') AS bucket",
            grain_name(grain)
        ));
    }
    for (position, dimension) in query.group_by.iter().enumerate() {
        let column = column(source, dimension);
        select.push(format!("fact.{column}::text AS d{position}"));
    }
    let value = match &definition.measure {
        Measure::Simple { aggregate, column } => {
            let target = column
                .as_deref()
                .map_or_else(|| "*".to_owned(), |column| format!("fact.{column}"));
            let function = match aggregate {
                Aggregate::Count => "count",
                Aggregate::Sum => "sum",
                Aggregate::Avg => "avg",
                Aggregate::Min => "min",
                Aggregate::Max => "max",
            };
            format!("{function}({target})")
        }
        Measure::Ratio { numerator } => {
            let counted = conditions(builder, source, numerator).join(" AND ");
            format!("count(*) FILTER (WHERE {counted})::float8 / NULLIF(count(*), 0)")
        }
        Measure::Percentile { column, percentile } => {
            let percentile = builder.bind(Bind::Float(*percentile));
            format!("percentile_cont({percentile}::float8) WITHIN GROUP (ORDER BY fact.{column})")
        }
    };
    select.push(format!("({value})::float8 AS value"));

    let mut predicates = vec![format!("{time} >= {from}"), format!("{time} < {to}")];
    if let Some(project) = project {
        predicates.push(format!("fact.project_id = {project}"));
    }
    predicates.extend(conditions(builder, source, &definition.filters));
    predicates.extend(conditions(builder, source, &query.filters));

    let grouped = usize::from(query.time.grain.is_some()) + query.group_by.len();
    let group_by = if grouped == 0 {
        String::new()
    } else {
        let positions = (2..=grouped + 1)
            .map(|position| position.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!(" GROUP BY {positions}")
    };
    format!(
        "SELECT {} FROM {} fact WHERE {}{group_by}",
        select.join(", "),
        source.view,
        predicates.join(" AND "),
    )
}

/// The column of a dimension the compiler already checked.
fn column(source: &Source, dimension: &AnalyticsName) -> &'static str {
    source
        .dimension(dimension.as_str())
        .unwrap_or_else(|| unreachable!("{} was checked", dimension))
}

fn conditions(builder: &mut Builder, source: &Source, filters: &[Filter]) -> Vec<String> {
    filters
        .iter()
        .map(|filter| {
            let column = format!("fact.{}::text", column(source, &filter.dimension));
            match filter.op {
                FilterOp::Eq => {
                    let value = builder.bind(Bind::Text(filter.values[0].clone()));
                    format!("{column} = {value}")
                }
                FilterOp::Ne => {
                    let value = builder.bind(Bind::Text(filter.values[0].clone()));
                    format!("{column} IS DISTINCT FROM {value}")
                }
                FilterOp::In => {
                    let values = builder.bind(Bind::Texts(filter.values.clone()));
                    format!("{column} = ANY({values})")
                }
            }
        })
        .collect()
}
