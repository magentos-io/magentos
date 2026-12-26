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

/// The dimension no rollup keeps: one value per task would make a row per
/// task and hour, and a question about one task reads its few facts as they are.
pub const UNROLLED: &str = "task";

impl Source {
    /// The columns its rollup is keyed by: every dimension but [`UNROLLED`].
    pub fn rolled_columns(&self) -> Vec<&'static str> {
        self.dimensions
            .iter()
            .filter(|(name, _)| *name != UNROLLED)
            .map(|(_, column)| *column)
            .collect()
    }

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
pub const SOURCES: [Source; 14] = [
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
            ("task", "task_id"),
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
            ("task", "task_id"),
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
    // What runners report: never `observed`.
    Source {
        name: "phases",
        view: "phases",
        times: &["started_at", "ended_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("phase", "phase"),
            ("outcome", "outcome"),
            ("task", "task_id"),
            ("trust", "trust"),
        ],
        measures: &["duration_seconds"],
        rollup: None,
    },
    Source {
        name: "checks",
        view: "checks",
        times: &["started_at", "ended_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("check", "name"),
            ("outcome", "outcome"),
            ("task", "task_id"),
            ("trust", "trust"),
        ],
        measures: &["duration_seconds"],
        rollup: None,
    },
    // `model` here is the model the harness reported using.
    Source {
        name: "usage",
        view: "usage",
        times: &["at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("task", "task_id"),
            ("trust", "trust"),
        ],
        measures: &[
            "input_tokens",
            "output_tokens",
            "cache_read_tokens",
            "cache_write_tokens",
            "total_tokens",
            "cost_usd",
        ],
        rollup: None,
    },
    // OpenTelemetry points agents sent: `name` is the instrument's.
    Source {
        name: "points",
        view: "points",
        times: &["at"],
        dimensions: &[
            COMMON[0],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("name", "name"),
            ("unit", "unit"),
            ("kind", "kind"),
            ("service", "service"),
            ("trust", "trust"),
        ],
        measures: &["value", "count"],
        rollup: None,
    },
    // Runner hosts' slots, one row per slot each time a host's availability
    // changed: `state` is busy or idle.
    Source {
        name: "availability",
        view: "availability",
        times: &["at"],
        dimensions: &[
            COMMON[0],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("host", "host_id"),
            ("state", "state"),
            ("trust", "trust"),
        ],
        measures: &[],
        rollup: None,
    },
    // What guardrails decided, one row per judgement (docs/GUARDRAILS.md).
    Source {
        name: "guardrail_evaluations",
        view: "guardrail_evaluations",
        times: &["evaluated_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("moment", "moment"),
            ("verdict", "verdict"),
            ("task", "task_id"),
        ],
        measures: &[],
        rollup: None,
    },
    // What agents found when they tested and reviewed a change, one row per
    // report (docs/VERIFICATION.md).
    Source {
        name: "verifications",
        view: "verifications",
        times: &["reported_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("kind", "kind"),
            ("outcome", "outcome"),
            ("container", "container"),
            ("change", "change_id"),
            ("task", "task_id"),
        ],
        measures: &["checks", "failed_checks", "findings"],
        rollup: None,
    },
    // What each node of each tree found, one row per node and judgement.
    Source {
        name: "guardrail_nodes",
        view: "guardrail_nodes",
        times: &["evaluated_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("guardrail", "guardrail"),
            ("node", "node_path"),
            ("node_kind", "node_kind"),
            ("result", "result"),
            ("moment", "moment"),
            ("verdict", "verdict"),
            ("task", "task_id"),
        ],
        measures: &[],
        rollup: None,
    },
    // The skills handed to each task's agent, with how its attempt ended
    // (docs/SKILLS.md). Delivered, not used: the harness does not say.
    Source {
        name: "skill_deliveries",
        view: "skill_deliveries",
        times: &["delivered_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("skill", "skill"),
            ("version", "version"),
            ("scope", "scope"),
            ("outcome", "outcome"),
            ("task", "task_id"),
        ],
        measures: &["duration_seconds"],
        rollup: None,
    },
    // What happened to each flow run: started, advanced, blocked at a gate,
    // finished (docs/FLOWS.md).
    Source {
        name: "flow_events",
        view: "flow_events",
        times: &["occurred_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("flow", "flow"),
            ("flow_scope", "flow_scope"),
            ("step", "step_id"),
            ("event", "event_type"),
            ("status", "status"),
            ("task", "task_id"),
        ],
        measures: &["run_seconds"],
        rollup: None,
    },
    // Each split the API refused, by kind (docs/SUBTASKS.md).
    Source {
        name: "split_refusals",
        view: "split_refusals",
        times: &["occurred_at"],
        dimensions: &[
            COMMON[0],
            COMMON[1],
            COMMON[2],
            COMMON[3],
            COMMON[4],
            ("kind", "kind"),
            ("task", "task_id"),
        ],
        measures: &[],
        rollup: None,
    },
];

/// The source named `name`.
pub fn source(name: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|source| source.name == name)
}
