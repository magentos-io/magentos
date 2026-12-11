//! `magentos analytics` implementations: metrics by dimensions over time,
//! read from the analytics service through the API.

mod watch;

use chrono::{DateTime, Duration, DurationRound, Utc};
use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{
    AgentId, AlertRuleSpec, AnalyticsName, DefineMetricRequest, EstimateName, EstimateQuery,
    Filter, FilterOp, MetricQuery, MetricResult, MetricSpec, PriceDefinition, ProjectId,
    RepositoryId, TimeGrain, TimeRange, validate_price,
};

use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Analytics operations.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List the metrics a query may name, with their unit and dimensions.
    Metrics,
    /// Ask for metrics by dimensions over time.
    Query(QueryArgs),
    /// How current the analytics are.
    Freshness,
    /// Follow what is going on now: attempts running, tasks waiting, runner
    /// slots, the last minutes, and alerts firing, redrawn as it changes.
    Watch(watch::Args),
    /// Define a metric, or its next version, from a TOML file shaped like one
    /// `[[metrics]]` entry of `metrics.toml` (administrators and the
    /// operator).
    Define(DefineArgs),
    /// The alert rules you may see, and where each stands.
    Alerts,
    /// Define an alert rule, or its next version, from a TOML file
    /// (administrators and the operator).
    DefineAlert {
        /// The TOML file.
        file: std::path::PathBuf,
    },
    /// Remove an alert rule (administrators and the operator).
    RemoveAlert {
        /// Its name.
        name: String,
    },
    /// A distribution estimated from the facts: `attempt-duration`,
    /// `attempt-success`, or `attempt-cost`.
    Estimate(EstimateArgs),
    /// What model tokens cost, by model and from when.
    Prices,
    /// Set what a model's tokens cost from a moment on, in US dollars per
    /// million tokens (administrators and the operator).
    SetPrice(SetPriceArgs),
}

/// Reads a definition from a TOML file.
fn read_toml<T: serde::de::DeserializeOwned>(file: &std::path::Path) -> Result<T, CliError> {
    let text = std::fs::read_to_string(file)
        .map_err(|error| CliError::Context(format!("{}: {error}", file.display())))?;
    toml::from_str(&text).map_err(|error| CliError::Context(format!("{}: {error}", file.display())))
}

/// Arguments for a definition.
#[derive(ClapArgs)]
pub(crate) struct DefineArgs {
    /// The TOML file.
    file: std::path::PathBuf,
    /// The one project that sees the metric; every caller without it.
    #[arg(long)]
    project: Option<Uuid>,
}

/// An estimate on the command line.
#[derive(Clone, Copy, ValueEnum)]
#[expect(
    clippy::enum_variant_names,
    reason = "the variants are the estimates' names on the command line"
)]
enum Estimator {
    AttemptDuration,
    AttemptSuccess,
    AttemptCost,
}

/// Arguments for an estimate.
#[derive(ClapArgs)]
pub(crate) struct EstimateArgs {
    /// What to estimate.
    name: Estimator,
    /// The project.
    #[arg(long)]
    project: Option<Uuid>,
    /// The repository.
    #[arg(long)]
    repository: Option<Uuid>,
    /// The agent, with `--repository`.
    #[arg(long)]
    agent: Option<Uuid>,
}

/// Arguments for a price.
#[derive(ClapArgs)]
pub(crate) struct SetPriceArgs {
    /// The model, as harnesses report it, such as `claude-opus-5-5`.
    model: String,
    /// From when, RFC 3339; usage before keeps its earlier price.
    #[arg(long)]
    from: DateTime<Utc>,
    /// Per million tokens read, besides cache reads.
    #[arg(long)]
    input: f64,
    /// Per million tokens written.
    #[arg(long)]
    output: f64,
    /// Per million tokens read from the prompt cache.
    #[arg(long, default_value_t = 0.0)]
    cache_read: f64,
    /// Per million tokens written to the prompt cache.
    #[arg(long, default_value_t = 0.0)]
    cache_write: f64,
}

impl Command {
    /// Runs one analytics operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Metrics => {
                let catalog = client.api().analytics_metrics().await?;
                println!("{}", serde_json::to_string(&catalog)?);
            }
            Self::Query(args) => {
                let table = args.table;
                let query = args.into_query(Utc::now())?;
                let result = client.api().analytics_query(&query).await?;
                if table {
                    print!("{}", render(&result));
                } else {
                    println!("{}", serde_json::to_string(&result)?);
                }
            }
            Self::Watch(args) => watch::run(client, args).await?,
            Self::Freshness => {
                let freshness = client.api().analytics_freshness().await?;
                println!("{}", serde_json::to_string(&freshness)?);
            }
            Self::Alerts => {
                let alerts = client.api().analytics_alerts().await?;
                println!("{}", serde_json::to_string(&alerts)?);
            }
            Self::DefineAlert { file } => {
                let rule: AlertRuleSpec = read_toml(&file)?;
                let rule = client.api().analytics_define_alert(&rule).await?;
                println!("{}", serde_json::to_string(&rule)?);
            }
            Self::RemoveAlert { name } => {
                let rule = client
                    .api()
                    .analytics_remove_alert(&self::name(name)?)
                    .await?;
                println!("{}", serde_json::to_string(&rule)?);
            }
            Self::Define(args) => {
                let spec: MetricSpec = read_toml(&args.file)?;
                let request = DefineMetricRequest {
                    spec,
                    project: args.project.map(ProjectId),
                };
                let metric = client.api().analytics_define_metric(&request).await?;
                println!("{}", serde_json::to_string(&metric)?);
            }
            Self::Estimate(args) => {
                let name = match args.name {
                    Estimator::AttemptDuration => EstimateName::AttemptDuration,
                    Estimator::AttemptSuccess => EstimateName::AttemptSuccess,
                    Estimator::AttemptCost => EstimateName::AttemptCost,
                };
                let query = EstimateQuery {
                    project: args.project.map(ProjectId),
                    repository: args.repository.map(RepositoryId),
                    agent: args.agent.map(AgentId),
                };
                let estimate = client.api().analytics_estimate(name, &query).await?;
                println!("{}", serde_json::to_string(&estimate)?);
            }
            Self::Prices => {
                let prices = client.api().analytics_prices().await?;
                println!("{}", serde_json::to_string(&prices)?);
            }
            Self::SetPrice(args) => {
                let price = PriceDefinition {
                    model: args.model,
                    valid_from: args.from,
                    input_per_mtok: args.input,
                    output_per_mtok: args.output,
                    cache_read_per_mtok: args.cache_read,
                    cache_write_per_mtok: args.cache_write,
                };
                validate_price(&price).map_err(|error| CliError::Context(error.to_string()))?;
                let price = client.api().analytics_define_price(&price).await?;
                println!("{}", serde_json::to_string(&price)?);
            }
        }
        Ok(())
    }
}

/// A time grain on the command line.
#[derive(Clone, Copy, ValueEnum)]
enum Grain {
    Hour,
    Day,
    Week,
    Month,
}

impl From<Grain> for TimeGrain {
    fn from(grain: Grain) -> Self {
        match grain {
            Grain::Hour => Self::Hour,
            Grain::Day => Self::Day,
            Grain::Week => Self::Week,
            Grain::Month => Self::Month,
        }
    }
}

/// Arguments for a query.
#[derive(ClapArgs)]
pub(crate) struct QueryArgs {
    /// Metrics, such as `attempt.success_rate`; `analytics metrics` lists them.
    #[arg(required = true)]
    metrics: Vec<String>,
    /// Dimension to group by, such as `repository`; repeat for up to three.
    #[arg(long = "by")]
    group_by: Vec<String>,
    /// Keep facts whose dimension matches: `harness=codex`, `outcome!=released`,
    /// or `model=a,b` for any of several values; repeat to keep only facts
    /// matching all.
    #[arg(long = "filter")]
    filters: Vec<String>,
    /// How far back the range goes from the next full hour, such as `24h`,
    /// `7d`, or `4w`; ignored with `--from`.
    #[arg(long, default_value = "7d")]
    since: String,
    /// Start of the range, RFC 3339, such as `2026-11-01T00:00:00Z`.
    #[arg(long)]
    from: Option<DateTime<Utc>>,
    /// End of the range, RFC 3339; by default the next full hour.
    #[arg(long)]
    to: Option<DateTime<Utc>>,
    /// Bucket size; without one, one value over the whole range.
    #[arg(long)]
    grain: Option<Grain>,
    /// Most rows returned.
    #[arg(long)]
    limit: Option<u32>,
    /// Print an aligned table instead of JSON.
    #[arg(long)]
    table: bool,
}

impl QueryArgs {
    /// The query these arguments ask for, at `now`. The range ends on the
    /// hour by default, so the service can read its hourly rollups.
    fn into_query(self, now: DateTime<Utc>) -> Result<MetricQuery, CliError> {
        let next_hour = now
            .duration_trunc(Duration::hours(1))
            .map_err(|error| CliError::Context(error.to_string()))?
            + Duration::hours(1);
        let to = self.to.unwrap_or(next_hour);
        let from = match self.from {
            Some(from) => from,
            None => to - parse_span(&self.since)?,
        };
        Ok(MetricQuery {
            metrics: self
                .metrics
                .into_iter()
                .map(name)
                .collect::<Result<_, _>>()?,
            group_by: self
                .group_by
                .into_iter()
                .map(name)
                .collect::<Result<_, _>>()?,
            filters: self
                .filters
                .iter()
                .map(|filter| parse_filter(filter))
                .collect::<Result<_, _>>()?,
            time: TimeRange {
                from,
                to,
                grain: self.grain.map(TimeGrain::from),
            },
            limit: self.limit,
        })
    }
}

fn name(value: String) -> Result<AnalyticsName, CliError> {
    AnalyticsName::new(value.clone()).map_err(|_| {
        CliError::Context(format!(
            "{value} is not a metric or dimension name: lower-case words joined by dots"
        ))
    })
}

/// Parses `24h`, `7d`, or `4w`.
fn parse_span(value: &str) -> Result<Duration, CliError> {
    let invalid =
        || CliError::Context(format!("--since {value}: expected a number and h, d, or w"));
    let (count, unit) = value.split_at(value.len().saturating_sub(1));
    let count: i64 = count
        .parse()
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(invalid)?;
    match unit {
        "h" => Ok(Duration::hours(count)),
        "d" => Ok(Duration::days(count)),
        "w" => Ok(Duration::weeks(count)),
        _ => Err(invalid()),
    }
}

/// Parses `dimension=value`, `dimension!=value`, or `dimension=a,b`.
fn parse_filter(value: &str) -> Result<Filter, CliError> {
    let invalid = || {
        CliError::Context(format!(
            "--filter {value}: expected dimension=value, dimension!=value, or dimension=a,b"
        ))
    };
    let (dimension, op, values) = if let Some((dimension, values)) = value.split_once("!=") {
        (dimension, FilterOp::Ne, values)
    } else if let Some((dimension, values)) = value.split_once('=') {
        let op = if values.contains(',') {
            FilterOp::In
        } else {
            FilterOp::Eq
        };
        (dimension, op, values)
    } else {
        return Err(invalid());
    };
    let values: Vec<String> = values
        .split(',')
        .map(str::trim)
        .map(str::to_owned)
        .collect();
    if values.iter().any(String::is_empty) || (op == FilterOp::Ne && values.len() > 1) {
        return Err(invalid());
    }
    Ok(Filter {
        dimension: name(dimension.trim().to_owned())?,
        op,
        values,
    })
}

/// The result as aligned columns, a header line first; an empty value is
/// shown as `-`.
fn render(result: &MetricResult) -> String {
    let header: Vec<String> = result
        .columns
        .iter()
        .map(|column| match &column.unit {
            Some(unit) => format!("{} ({unit})", column.name),
            None => column.name.clone(),
        })
        .collect();
    let rows: Vec<Vec<String>> = result
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| match value {
                    serde_json::Value::Null => "-".to_owned(),
                    serde_json::Value::String(text) => text.clone(),
                    serde_json::Value::Number(number) => match number.as_f64() {
                        Some(float) if float.fract() == 0.0 && float.abs() < 1e15 => {
                            format!("{float:.0}")
                        }
                        Some(float) => format!("{float:.3}"),
                        None => number.to_string(),
                    },
                    other => other.to_string(),
                })
                .collect()
        })
        .collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|index| {
            rows.iter()
                .map(|row| row[index].chars().count())
                .chain([header[index].chars().count()])
                .max()
                .unwrap_or_default()
        })
        .collect();
    let line = |cells: &[String]| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        format!("{}\n", padded.join("  ").trim_end())
    };
    let mut text = line(&header);
    for row in &rows {
        text.push_str(&line(row));
    }
    if result.truncated {
        text.push_str("… more rows; raise --limit or narrow the query\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use clap::Parser;
    use magentos_contracts::{Column, ColumnKind, Freshness};
    use serde_json::json;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }

    fn query(arguments: &[&str]) -> Result<MetricQuery, CliError> {
        let mut line = vec!["magentos", "query"];
        line.extend(arguments);
        let Command::Query(args) = Cli::try_parse_from(line).unwrap().command else {
            unreachable!()
        };
        args.into_query(Utc.with_ymd_and_hms(2026, 11, 23, 14, 25, 0).unwrap())
    }

    #[test]
    fn the_default_range_ends_on_the_next_full_hour() {
        let query = query(&["attempt.started", "--since", "24h", "--grain", "hour"]).unwrap();
        assert_eq!(
            query.time.to,
            Utc.with_ymd_and_hms(2026, 11, 23, 15, 0, 0).unwrap()
        );
        assert_eq!(
            query.time.from,
            Utc.with_ymd_and_hms(2026, 11, 22, 15, 0, 0).unwrap()
        );
        assert_eq!(query.time.grain, Some(TimeGrain::Hour));
    }

    #[test]
    fn filters_read_as_equal_different_or_any_of() {
        let query = query(&[
            "attempt.ended",
            "--by",
            "outcome",
            "--filter",
            "harness=codex",
            "--filter",
            "outcome!=released",
            "--filter",
            "model=a, b",
        ])
        .unwrap();
        let ops: Vec<_> = query
            .filters
            .iter()
            .map(|filter| (filter.op, filter.values.len()))
            .collect();
        assert_eq!(
            ops,
            [(FilterOp::Eq, 1), (FilterOp::Ne, 1), (FilterOp::In, 2)]
        );
        assert_eq!(query.filters[2].values, ["a", "b"]);

        for wrong in ["harness", "harness=", "outcome!=a,b", "Harness=x"] {
            assert!(query_with_filter(wrong).is_err(), "{wrong}");
        }
        assert!(super::parse_span("7x").is_err());
        assert!(super::parse_span("0d").is_err());
    }

    fn query_with_filter(filter: &str) -> Result<MetricQuery, CliError> {
        query(&["attempt.ended", "--filter", filter])
    }

    #[test]
    fn a_table_aligns_columns_and_shows_gaps() {
        let column = |name: &str, kind, unit: Option<&str>| Column {
            name: name.to_owned(),
            kind,
            unit: unit.map(str::to_owned),
        };
        let result = MetricResult {
            columns: vec![
                column("repository", ColumnKind::Dimension, None),
                column("attempt.ended", ColumnKind::Metric, Some("count")),
                column("attempt.success_rate", ColumnKind::Metric, Some("ratio")),
            ],
            rows: vec![
                vec![json!("api"), json!(12.0), json!(0.5)],
                vec![json!("web-frontend"), json!(3.0), json!(null)],
            ],
            truncated: true,
            freshness: Freshness {
                as_of: None,
                lag_seconds: None,
            },
        };
        assert_eq!(
            render(&result),
            "repository    attempt.ended (count)  attempt.success_rate (ratio)\n\
             api           12                     0.500\n\
             web-frontend  3                      -\n\
             … more rows; raise --limit or narrow the query\n"
        );
    }

    #[test]
    fn a_metric_file_reads_like_an_entry_of_metrics_toml() {
        let spec: MetricSpec = toml::from_str(
            "name = \"attempt.expired\"\n\
             description = \"Attempts whose lease lapsed.\"\n\
             unit = \"count\"\n\
             source = \"attempts\"\n\
             time = \"ended_at\"\n\
             kind = \"simple\"\n\
             aggregate = \"count\"\n\
             filters = [{ dimension = \"outcome\", op = \"eq\", values = [\"expired\"] }]\n",
        )
        .unwrap();
        assert_eq!(spec.name.as_str(), "attempt.expired");
        assert_eq!(spec.filters.len(), 1);
    }

    #[test]
    fn an_alert_file_reads_as_documented() {
        let rule: AlertRuleSpec = toml::from_str(
            "name = \"attempts.slo\"\n\
             description = \"95% of attempts succeed.\"\n\
             window_minutes = 360\n\
             condition = { kind = \"burn_rate\", metric = \"attempt.success_rate\", objective = 0.95, factor = 6.0 }\n",
        )
        .unwrap();
        assert_eq!(rule.condition.metric().as_str(), "attempt.success_rate");
        assert_eq!(magentos_contracts::validate_alert_rule(&rule), Ok(()));
    }
}
