//! Metric definitions: what a metric reads and how it aggregates, in TOML.

use std::{collections::BTreeMap, fs, path::Path};

use magentos_contracts::{
    AnalyticsName, Filter, FilterOp, MetricCatalog, MetricDescriptor, MetricKind,
};
use serde::Deserialize;
use thiserror::Error;

use super::sources::{self, Source};

/// The built-in metrics.
const BUILT_IN: &str = include_str!("metrics.toml");

/// How a simple metric aggregates.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Aggregate {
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
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Measure {
    /// One aggregate.
    Simple {
        /// Which.
        aggregate: Aggregate,
        /// Of what: required but for `count`.
        #[serde(default)]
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
    /// A level: `column` summed across what the query does not group by at
    /// each sample, then aggregated by `over_time` across a bucket's samples.
    Gauge {
        /// The level.
        column: String,
        /// `avg`, `min`, or `max`.
        over_time: Aggregate,
    },
}

/// One metric.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MetricDefinition {
    /// Its name.
    pub name: AnalyticsName,
    /// What it measures, for people.
    pub description: String,
    /// Its unit, such as `count`, `seconds`, or `ratio`.
    pub unit: String,
    /// The source it reads.
    pub source: String,
    /// The column of the source its facts are bucketed and ranged by.
    pub time: String,
    /// What a fact passes to count, besides the query's filters.
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// How it aggregates.
    #[serde(flatten)]
    pub measure: Measure,
}

/// Why a definition is refused.
#[derive(Debug, Error, PartialEq)]
pub enum DefinitionError {
    /// The TOML does not parse.
    #[error("{file}: {message}")]
    Toml {
        /// Where it came from.
        file: String,
        /// Why.
        message: String,
    },
    /// A file could not be read.
    #[error("{file}: {message}")]
    Io {
        /// Which.
        file: String,
        /// Why.
        message: String,
    },
    /// It names something its source does not have.
    #[error("metric {metric}: {problem}")]
    Invalid {
        /// The metric.
        metric: AnalyticsName,
        /// What is wrong.
        problem: String,
    },
}

impl TryFrom<&magentos_contracts::MetricSpec> for MetricDefinition {
    type Error = DefinitionError;

    /// The same metric: the contract and this type share their shape, which
    /// a test holds for every built-in metric.
    fn try_from(spec: &magentos_contracts::MetricSpec) -> Result<Self, Self::Error> {
        let invalid = |error: serde_json::Error| DefinitionError::Invalid {
            metric: spec.name.clone(),
            problem: error.to_string(),
        };
        serde_json::from_value(serde_json::to_value(spec).map_err(invalid)?).map_err(invalid)
    }
}

impl MetricDefinition {
    /// Checks every name against the source, and returns it.
    pub fn check(&self) -> Result<&'static Source, DefinitionError> {
        let invalid = |problem: String| DefinitionError::Invalid {
            metric: self.name.clone(),
            problem,
        };
        let source = sources::source(&self.source)
            .ok_or_else(|| invalid(format!("no source is named {}", self.source)))?;
        if !source.times.contains(&self.time.as_str()) {
            return Err(invalid(format!(
                "{} has no time column {}; it has {:?}",
                source.name, self.time, source.times
            )));
        }
        let measured = |column: &str| {
            if source.measures.contains(&column) {
                Ok(())
            } else {
                Err(invalid(format!(
                    "{} cannot aggregate {column}; it can {:?}",
                    source.name, source.measures
                )))
            }
        };
        let mut filters: Vec<&Filter> = self.filters.iter().collect();
        match &self.measure {
            Measure::Simple {
                aggregate: Aggregate::Count,
                column,
            } => {
                if let Some(column) = column {
                    measured(column)?;
                }
            }
            Measure::Simple { column, .. } => {
                measured(column.as_deref().ok_or_else(|| {
                    invalid("every aggregate but count needs a column".to_owned())
                })?)?;
            }
            Measure::Ratio { numerator } => {
                if numerator.is_empty() {
                    return Err(invalid("a ratio needs a numerator filter".to_owned()));
                }
                filters.extend(numerator);
            }
            Measure::Gauge { column, over_time } => {
                measured(column)?;
                if !matches!(over_time, Aggregate::Avg | Aggregate::Min | Aggregate::Max) {
                    return Err(invalid(
                        "a gauge is aggregated over time by avg, min, or max".to_owned(),
                    ));
                }
            }
            Measure::Percentile { column, percentile } => {
                measured(column)?;
                if !(*percentile > 0.0 && *percentile < 1.0) {
                    return Err(invalid("a percentile is between 0 and 1".to_owned()));
                }
            }
        }
        for filter in filters {
            if source.dimension(filter.dimension.as_str()).is_none() {
                return Err(invalid(format!(
                    "{} has no dimension {}",
                    source.name, filter.dimension
                )));
            }
            let count = filter.values.len();
            let fits = match filter.op {
                FilterOp::Eq | FilterOp::Ne => count == 1,
                FilterOp::In => count >= 1,
            };
            if !fits {
                return Err(invalid(format!(
                    "the filter on {} has the wrong number of values",
                    filter.dimension
                )));
            }
        }
        Ok(source)
    }

    /// How the catalog shows it.
    pub fn descriptor(&self, source: &Source) -> MetricDescriptor {
        MetricDescriptor {
            name: self.name.clone(),
            kind: match self.measure {
                Measure::Simple { .. } => MetricKind::Simple,
                Measure::Ratio { .. } => MetricKind::Ratio,
                Measure::Percentile { .. } => MetricKind::Percentile,
                Measure::Gauge { .. } => MetricKind::Gauge,
            },
            unit: self.unit.clone(),
            description: self.description.clone(),
            dimensions: source
                .dimensions
                .iter()
                .filter_map(|(name, _)| AnalyticsName::new(*name).ok())
                .collect(),
        }
    }
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    metrics: Vec<MetricDefinition>,
}

/// A checked metric and the source it reads.
#[derive(Clone, Debug)]
pub struct Metric {
    /// The definition.
    pub definition: MetricDefinition,
    /// Its source.
    pub source: &'static Source,
}

/// Every metric a query may name.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    metrics: BTreeMap<AnalyticsName, Metric>,
}

impl Catalog {
    /// The built-in metrics.
    pub fn built_in() -> Self {
        let mut catalog = Self::default();
        catalog
            .add_toml("metrics.toml", BUILT_IN)
            .expect("the built-in metrics are valid");
        catalog
    }

    /// The built-in metrics, then each `*.toml` file of `directory` in name
    /// order, a later definition replacing an earlier one of the same name.
    pub fn with_directory(directory: &Path) -> Result<Self, DefinitionError> {
        let mut catalog = Self::built_in();
        let io = |error: std::io::Error| DefinitionError::Io {
            file: directory.display().to_string(),
            message: error.to_string(),
        };
        let mut files: Vec<_> = fs::read_dir(directory)
            .map_err(io)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .collect();
        files.sort();
        for path in files {
            let text = fs::read_to_string(&path).map_err(io)?;
            catalog.add_toml(&path.display().to_string(), &text)?;
        }
        Ok(catalog)
    }

    /// Adds, or replaces, one metric.
    pub fn add(&mut self, definition: MetricDefinition) -> Result<(), DefinitionError> {
        let source = definition.check()?;
        self.metrics
            .insert(definition.name.clone(), Metric { definition, source });
        Ok(())
    }

    /// Whether a metric is named `name`.
    pub fn contains(&self, name: &AnalyticsName) -> bool {
        self.metrics.contains_key(name)
    }

    /// Adds, or replaces, the metrics of one TOML file.
    pub fn add_toml(&mut self, file: &str, text: &str) -> Result<(), DefinitionError> {
        let parsed: File = toml::from_str(text).map_err(|error| DefinitionError::Toml {
            file: file.to_owned(),
            message: error.to_string(),
        })?;
        for definition in parsed.metrics {
            let source = definition.check()?;
            self.metrics
                .insert(definition.name.clone(), Metric { definition, source });
        }
        Ok(())
    }

    /// The metric named `name`.
    pub fn get(&self, name: &AnalyticsName) -> Option<&Metric> {
        self.metrics.get(name)
    }

    /// Every metric, by name.
    pub fn describe(&self) -> MetricCatalog {
        MetricCatalog {
            metrics: self
                .metrics
                .values()
                .map(|metric| metric.definition.descriptor(metric.source))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_metric_reads_the_same_as_the_api_writes_it() {
        #[derive(Deserialize)]
        struct Specs {
            metrics: Vec<magentos_contracts::MetricSpec>,
        }
        let specs: Specs = toml::from_str(BUILT_IN).unwrap();
        let catalog = Catalog::built_in();
        assert_eq!(specs.metrics.len(), catalog.metrics.len());
        for spec in &specs.metrics {
            let definition = MetricDefinition::try_from(spec).unwrap();
            assert_eq!(&definition, &catalog.get(&spec.name).unwrap().definition);
        }
    }

    #[test]
    fn the_built_in_metrics_are_valid() {
        let catalog = Catalog::built_in();
        assert!(catalog.describe().metrics.len() >= 10);
    }

    #[test]
    fn a_definition_names_only_what_its_source_has() {
        let mut catalog = Catalog::default();
        for (wrong, problem) in [
            (r#"source = "nowhere""#, "no source"),
            (
                r#"source = "attempts"
time = "created_at""#,
                "no time column",
            ),
        ] {
            let text = format!(
                "[[metrics]]\nname = \"x.y\"\ndescription = \"\"\nunit = \"count\"\n\
                 kind = \"simple\"\naggregate = \"count\"\n{wrong}\n{}",
                if wrong.contains("time") {
                    ""
                } else {
                    "time = \"ended_at\""
                }
            );
            let error = catalog.add_toml("test.toml", &text).unwrap_err();
            assert!(error.to_string().contains(problem), "{error}");
        }
        let injected = r#"[[metrics]]
name = "x.y"
description = ""
unit = "seconds"
source = "attempts"
time = "ended_at"
kind = "percentile"
column = "duration_seconds); DROP TABLE raw_events; --"
percentile = 0.5
"#;
        assert!(catalog.add_toml("test.toml", injected).is_err());
    }
}
