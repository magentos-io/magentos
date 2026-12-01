//! What metrics may read: the query views, the dimensions each is cut by,
//! and the columns a metric may aggregate. The list is closed: a metric
//! definition, built in or made through the API, only ever names these, so
//! no SQL a caller writes reaches the database.

/// A view metrics read.
#[derive(Debug, Eq, PartialEq)]
pub struct Source {
    /// Its name in metric definitions.
    pub name: &'static str,
    /// The view.
    pub view: &'static str,
    /// The columns a metric may bucket time by.
    pub times: &'static [&'static str],
    /// Each dimension's name and column.
    pub dimensions: &'static [(&'static str, &'static str)],
    /// The columns a metric may aggregate, all numbers.
    pub measures: &'static [&'static str],
    /// Its hourly rollup, with a row per time column, hour, and combination
    /// of dimensions: `facts`, then `<measure>_sum`, `_count`, `_min`, and
    /// `_max` per measure.
    pub rollup: Option<&'static str>,
}

impl Source {
    /// The column of dimension `name`.
    pub fn dimension(&self, name: &str) -> Option<&'static str> {
        self.dimensions
            .iter()
            .find(|(dimension, _)| *dimension == name)
            .map(|(_, column)| *column)
    }
}

/// The dimensions every source has, which scopes and most queries use.
const COMMON: [(&str, &str); 5] = [
    ("project", "project_id"),
    ("repository", "repository_id"),
    ("agent", "agent_id"),
    ("harness", "harness"),
    ("model", "model"),
];

/// Every source.
pub const SOURCES: [Source; 3] = [
    Source {
        name: "attempts",
        view: "attempts",
        times: &["claimed_at", "ended_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("outcome", "outcome"),
            ("trust", "trust"),
        ],
        measures: &["duration_seconds", "time_to_claim_seconds"],
        rollup: Some("rollup_attempts_hour"),
    },
    Source {
        name: "changes",
        view: "changes",
        times: &["proposed_at", "ended_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("status", "status"),
            ("trust", "trust"),
        ],
        measures: &["integration_seconds", "lead_seconds"],
        rollup: Some("rollup_changes_hour"),
    },
    // Tasks waiting at the end of each hour: itself a rollup.
    Source {
        name: "queue",
        view: "rollup_queue_hour",
        times: &["bucket"],
        dimensions: &[COMMON[0], COMMON[1]],
        measures: &["waiting"],
        rollup: None,
    },
];

/// The source named `name`.
pub fn source(name: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|source| source.name == name)
}
