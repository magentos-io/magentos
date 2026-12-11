//! Alert rules: defined through the API, versioned, evaluated on a timer
//! (and, for short windows, whenever the facts change), and announced as
//! events when they start or stop firing.
//!
//! A rule reads one metric over a window ending now, as its project (or the
//! deployment) would query it. A transition changes the rule's state and
//! writes its events to the outbox in one transaction, so an event is
//! published exactly when the state changed.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{
    ALERT_FIRED, ALERT_RESOLVED, AlertChanged, AlertCondition, AlertList, AlertRule, AlertRuleSpec,
    AlertState, AnalyticsName, MetricQuery, ProjectId, SLO_BREACHED, SloBreached, TimeRange,
    validate_alert_rule,
};
use sqlx::{PgPool, Postgres, Transaction, types::Json};
use tokio::{
    sync::{broadcast, watch},
    time::{Instant, sleep, sleep_until},
};
use uuid::Uuid;

use crate::{
    auth::Scope,
    db, defined,
    engine::{PostgresEngine, QueryEngine},
    error::AnalyticsError,
    estimates, outbox,
    semantic::{Catalog, compile, definition::Measure},
};

/// Rules reading this many minutes or fewer are evaluated again whenever the
/// facts change, not only on the timer.
pub const SHORT_WINDOW_MINUTES: u32 = 60;
/// Least time between two evaluations the facts trigger.
const WAKE_PAUSE: std::time::Duration = std::time::Duration::from_secs(5);

/// The rule a stored version holds; `None` once removed.
#[derive(sqlx::FromRow)]
struct Row {
    version: i32,
    definition: Option<Json<AlertRuleSpec>>,
    defined_by: String,
    defined_at: DateTime<Utc>,
    firing: Option<bool>,
    since: Option<DateTime<Utc>>,
    value: Option<f64>,
    evaluated_at: Option<DateTime<Utc>>,
}

impl Row {
    fn rule(self) -> Option<AlertRule> {
        Some(AlertRule {
            spec: self.definition?.0,
            version: u32::try_from(self.version).unwrap_or_default(),
            defined_by: self.defined_by,
            defined_at: self.defined_at,
            state: AlertState {
                firing: self.firing.unwrap_or_default(),
                since: self.since,
                value: self.value,
                evaluated_at: self.evaluated_at,
            },
        })
    }
}

const LATEST: &str = "SELECT rule.version, rule.definition, rule.defined_by, rule.defined_at,
        state.firing, state.since, state.value, state.evaluated_at
    FROM (SELECT DISTINCT ON (name) * FROM alert_rules ORDER BY name, version DESC) rule
    LEFT JOIN alert_states state ON state.name = rule.name";

/// The live rules `scope` sees, by name.
pub async fn list(pool: &PgPool, scope: Scope) -> Result<AlertList, AnalyticsError> {
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{LATEST}
         WHERE rule.definition IS NOT NULL
           AND ($1::uuid IS NULL OR rule.project_id IS NULL OR rule.project_id = $1)
         ORDER BY rule.name"
    ))
    .bind(scope.project().map(|project| project.0))
    .fetch_all(pool)
    .await?;
    Ok(AlertList {
        rules: rows.into_iter().filter_map(Row::rule).collect(),
    })
}

async fn latest(pool: &PgPool, name: &AnalyticsName) -> Result<Option<Row>, sqlx::Error> {
    sqlx::query_as(&format!("{LATEST} WHERE rule.name = $1"))
        .bind(name.as_str())
        .fetch_optional(pool)
        .await
}

/// Records `spec` as the next version of its rule, after checking it reads
/// a metric its project may query; the same rule again answers the current
/// version. The second value says whether a version was added.
pub async fn define(
    pool: &PgPool,
    base: &Catalog,
    actor: &str,
    spec: AlertRuleSpec,
) -> Result<(AlertRule, bool), AnalyticsError> {
    validate_alert_rule(&spec)?;
    let scope = spec.project.map_or(Scope::Deployment, Scope::Project);
    let catalog = defined::catalog(base, pool, scope).await?;
    let now = Utc::now();
    compile(
        &catalog,
        &query(&spec, now - Duration::hours(1), now),
        scope,
        1,
    )?;
    if let AlertCondition::BurnRate { metric, .. } = &spec.condition {
        let ratio = catalog
            .get(metric)
            .is_some_and(|metric| matches!(metric.definition.measure, Measure::Ratio { .. }));
        if !ratio {
            return Err(AnalyticsError::Validation(
                magentos_contracts::ValidationError::InvalidAlertCondition(
                    "a burn rate reads a ratio metric of good facts",
                ),
            ));
        }
    }

    let current = latest(pool, &spec.name).await?;
    if let Some(current) = current.as_ref().and_then(|row| row.definition.as_ref())
        && current.0 == spec
    {
        let rule = latest(pool, &spec.name).await?.and_then(Row::rule);
        return Ok((rule.expect("the rule was just read"), false));
    }
    let version = current.map_or(1, |row| row.version.saturating_add(1));
    let mut transaction = db::begin_change(pool, "alerts.define", Some(actor)).await?;
    insert(
        &mut transaction,
        &spec.name,
        version,
        spec.project,
        Some(&spec),
        actor,
    )
    .await?;
    transaction.commit().await?;
    let rule = latest(pool, &spec.name).await?.and_then(Row::rule);
    Ok((rule.expect("the rule was just written"), true))
}

/// Removes the rule `name` and returns it as it was; its state goes with it,
/// without an event.
pub async fn remove(
    pool: &PgPool,
    actor: &str,
    name: &AnalyticsName,
) -> Result<AlertRule, AnalyticsError> {
    let Some(current) = latest(pool, name)
        .await?
        .filter(|row| row.definition.is_some())
    else {
        return Err(AnalyticsError::NotFound(format!(
            "no alert rule is named {name}"
        )));
    };
    let mut transaction = db::begin_change(pool, "alerts.remove", Some(actor)).await?;
    insert(
        &mut transaction,
        name,
        current.version + 1,
        None,
        None,
        actor,
    )
    .await?;
    sqlx::query("DELETE FROM alert_states WHERE name = $1")
        .bind(name.as_str())
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(current.rule().expect("a live rule has a definition"))
}

async fn insert(
    transaction: &mut Transaction<'_, Postgres>,
    name: &AnalyticsName,
    version: i32,
    project: Option<ProjectId>,
    spec: Option<&AlertRuleSpec>,
    actor: &str,
) -> Result<(), AnalyticsError> {
    sqlx::query(
        "INSERT INTO alert_rules (name, version, project_id, definition, defined_by)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(name.as_str())
    .bind(version)
    .bind(project.map(|project| project.0))
    .bind(spec.map(Json))
    .bind(actor)
    .execute(&mut **transaction)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(database) if database.is_unique_violation() => {
            AnalyticsError::Conflict(format!("{name} changed meanwhile; try again"))
        }
        _ => AnalyticsError::Database(error),
    })?;
    Ok(())
}

/// The query reading a rule's metric over `from` to `to`, in one value.
fn query(spec: &AlertRuleSpec, from: DateTime<Utc>, to: DateTime<Utc>) -> MetricQuery {
    MetricQuery {
        metrics: vec![spec.condition.metric().clone()],
        group_by: Vec::new(),
        filters: spec.filters.clone(),
        time: TimeRange {
            from,
            to,
            grain: None,
        },
        limit: None,
    }
}

/// What one evaluation found.
struct Verdict {
    firing: bool,
    value: Option<f64>,
    summary: String,
    breach: Option<SloBreached>,
}

/// Evaluates rules against the analytics database.
pub struct Evaluator {
    pool: PgPool,
    engine: PostgresEngine,
    base: Catalog,
}

/// What a round of evaluation did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Round {
    /// Rules evaluated.
    pub evaluated: usize,
    /// Rules that started firing.
    pub fired: usize,
    /// Rules that stopped.
    pub resolved: usize,
}

impl Evaluator {
    /// An evaluator over `pool`, whose rules may read the metrics of `base`
    /// and those defined through the API.
    pub fn new(pool: PgPool, base: Catalog) -> Self {
        Self {
            engine: PostgresEngine::new(pool.clone()),
            pool,
            base,
        }
    }

    /// Evaluates every live rule at `now`. A rule that cannot be evaluated,
    /// such as one whose metric was redefined away, keeps its state.
    pub async fn evaluate(&self, now: DateTime<Utc>) -> Result<Round, AnalyticsError> {
        self.evaluate_rules(now, |_| true).await
    }

    /// Evaluates the live rules whose window is [`SHORT_WINDOW_MINUTES`] or
    /// shorter at `now`: those a change of the facts may tip soon.
    pub async fn evaluate_short(&self, now: DateTime<Utc>) -> Result<Round, AnalyticsError> {
        self.evaluate_rules(now, |rule| rule.spec.window_minutes <= SHORT_WINDOW_MINUTES)
            .await
    }

    async fn evaluate_rules(
        &self,
        now: DateTime<Utc>,
        chosen: impl Fn(&AlertRule) -> bool,
    ) -> Result<Round, AnalyticsError> {
        let rows: Vec<Row> = sqlx::query_as(&format!(
            "{LATEST} WHERE rule.definition IS NOT NULL ORDER BY rule.name"
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut round = Round::default();
        for rule in rows.into_iter().filter_map(Row::rule).filter(&chosen) {
            let verdict = match self.judge(&rule, now).await {
                Ok(verdict) => verdict,
                Err(error) => {
                    tracing::warn!(rule = %rule.spec.name, %error, "an alert rule cannot be evaluated");
                    continue;
                }
            };
            round.evaluated += 1;
            match self.record(&rule, verdict, now).await? {
                Some(true) => round.fired += 1,
                Some(false) => round.resolved += 1,
                None => {}
            }
        }
        Ok(round)
    }

    async fn value(
        &self,
        catalog: &Catalog,
        spec: &AlertRuleSpec,
        scope: Scope,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Option<f64>, AnalyticsError> {
        let compiled = compile(catalog, &query(spec, from, to), scope, 1)?;
        let result = self.engine.run(&compiled, scope, 1).await?;
        Ok(result
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(serde_json::Value::as_f64))
    }

    async fn judge(&self, rule: &AlertRule, now: DateTime<Utc>) -> Result<Verdict, AnalyticsError> {
        let spec = &rule.spec;
        let scope = spec.project.map_or(Scope::Deployment, Scope::Project);
        let catalog = defined::catalog(&self.base, &self.pool, scope).await?;
        let window = Duration::minutes(i64::from(spec.window_minutes));
        let from = now - window;
        let value = self.value(&catalog, spec, scope, from, now).await?;
        let metric = spec.condition.metric();
        Ok(match &spec.condition {
            AlertCondition::Threshold { above, below, .. } => {
                let over = value.zip(*above).filter(|(value, above)| value > above);
                let under = value.zip(*below).filter(|(value, below)| value < below);
                let summary = match (over, under) {
                    (Some((value, above)), _) => format!("{metric} is {value}, above {above}"),
                    (_, Some((value, below))) => format!("{metric} is {value}, below {below}"),
                    _ => format!("{metric} is back within its thresholds"),
                };
                Verdict {
                    firing: over.is_some() || under.is_some(),
                    value,
                    summary,
                    breach: None,
                }
            }
            AlertCondition::BurnRate {
                objective, factor, ..
            } => {
                let short = self
                    .value(&catalog, spec, scope, now - window / 12, now)
                    .await?;
                let burn = |ratio: f64| (1.0 - ratio) / (1.0 - objective);
                let firing = value
                    .zip(short)
                    .is_some_and(|(long, short)| burn(long) >= *factor && burn(short) >= *factor);
                let breach = value
                    .zip(short)
                    .filter(|_| firing)
                    .map(|(long, short)| SloBreached {
                        rule: spec.name.clone(),
                        version: rule.version,
                        project_id: spec.project,
                        objective: *objective,
                        good_ratio: long,
                        burn_rate: burn(long),
                        short_burn_rate: burn(short),
                        from,
                        to: now,
                    });
                let summary = match value {
                    Some(ratio) if firing => format!(
                        "{metric} is {ratio:.4} against an objective of {objective}: the error \
                         budget burns {:.1} times too fast",
                        burn(ratio)
                    ),
                    _ => format!("{metric} burns its error budget below {factor} times"),
                };
                Verdict {
                    firing,
                    value,
                    summary,
                    breach,
                }
            }
            AlertCondition::Baseline {
                baseline_days,
                change,
                ..
            } => {
                let baseline = self
                    .value(
                        &catalog,
                        spec,
                        scope,
                        from - Duration::days(i64::from(*baseline_days)),
                        from,
                    )
                    .await?;
                let moved = value
                    .zip(baseline)
                    .filter(|(_, baseline)| *baseline != 0.0)
                    .map(|(value, baseline)| (value - baseline) / baseline.abs());
                let firing = moved.is_some_and(|moved| {
                    if *change > 0.0 {
                        moved >= *change
                    } else {
                        moved <= *change
                    }
                });
                let summary = match (moved, baseline) {
                    (Some(moved), Some(baseline)) if firing => format!(
                        "{metric} moved {:+.0}% from its baseline of {baseline}",
                        moved * 100.0
                    ),
                    _ => format!("{metric} is near its baseline"),
                };
                Verdict {
                    firing,
                    value,
                    summary,
                    breach: None,
                }
            }
        })
    }

    /// Writes the verdict; on a transition, also the events. Returns whether
    /// the rule started (`true`) or stopped (`false`) firing.
    async fn record(
        &self,
        rule: &AlertRule,
        verdict: Verdict,
        now: DateTime<Utc>,
    ) -> Result<Option<bool>, AnalyticsError> {
        let spec = &rule.spec;
        let mut transaction = db::begin_change(&self.pool, "alerts.evaluate", None).await?;
        let (id, sequence, was_firing): (Uuid, i64, bool) = sqlx::query_as(
            "INSERT INTO alert_states (name) VALUES ($1)
             ON CONFLICT (name) DO UPDATE SET name = EXCLUDED.name
             RETURNING id, sequence, firing",
        )
        .bind(spec.name.as_str())
        .fetch_one(&mut *transaction)
        .await?;
        let changed = verdict.firing != was_firing;
        let mut sequence = sequence;
        if changed {
            let window = Duration::minutes(i64::from(spec.window_minutes));
            let event = AlertChanged {
                rule: spec.name.clone(),
                version: rule.version,
                project_id: spec.project,
                metric: spec.condition.metric().clone(),
                value: verdict.value,
                from: now - window,
                to: now,
                summary: verdict.summary,
            };
            let event_type = if verdict.firing {
                ALERT_FIRED
            } else {
                ALERT_RESOLVED
            };
            sequence += 1;
            outbox::enqueue(
                &mut transaction,
                event_type,
                "alert_rule",
                id,
                sequence,
                &event,
            )
            .await?;
            if let Some(breach) = &verdict.breach {
                sequence += 1;
                outbox::enqueue(
                    &mut transaction,
                    SLO_BREACHED,
                    "alert_rule",
                    id,
                    sequence,
                    breach,
                )
                .await?;
            }
        }
        sqlx::query(
            "UPDATE alert_states
             SET value = $2, evaluated_at = $3, sequence = $4,
                 firing = $5, since = CASE WHEN $6 THEN $3 ELSE since END
             WHERE name = $1",
        )
        .bind(spec.name.as_str())
        .bind(verdict.value)
        .bind(now)
        .bind(sequence)
        .bind(verdict.firing)
        .bind(changed)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(changed.then_some(verdict.firing))
    }
}

/// Evaluates every rule and publishes estimates every `interval`, and the
/// rules with a short window whenever `wakes` says the facts changed (once
/// per [`WAKE_PAUSE`] at most), until `shutdown` turns `true`.
pub async fn maintain(
    evaluator: Evaluator,
    interval: std::time::Duration,
    mut wakes: Option<broadcast::Receiver<()>>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        match evaluator.evaluate(Utc::now()).await {
            Ok(round) if round.fired + round.resolved > 0 => {
                tracing::info!(?round, "alert rules changed state");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "evaluating alert rules failed; retrying"),
        }
        if let Err(error) = estimates::publish_updates(&evaluator.pool).await {
            tracing::warn!(%error, "publishing estimates failed; retrying");
        }
        let deadline = Instant::now() + interval;
        loop {
            tokio::select! {
                () = sleep_until(deadline) => break,
                () = changed(&mut wakes) => {
                    match evaluator.evaluate_short(Utc::now()).await {
                        Ok(round) if round.fired + round.resolved > 0 => {
                            tracing::info!(?round, "alert rules changed state");
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::warn!(%error, "evaluating alert rules failed; retrying");
                        }
                    }
                    tokio::select! {
                        () = sleep(WAKE_PAUSE) => {}
                        stop = shutdown.wait_for(|stop| *stop) => if stop.is_ok() { return },
                    }
                    // What changed meanwhile is in the next evaluation.
                    if let Some(wakes) = &mut wakes {
                        while wakes.try_recv().is_ok() {}
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        return;
                    }
                }
            }
        }
    }
}

/// Waits until the facts change; forever without a source of wakes.
async fn changed(wakes: &mut Option<broadcast::Receiver<()>>) {
    let Some(receiver) = wakes else {
        return std::future::pending().await;
    };
    if let Err(broadcast::error::RecvError::Closed) = receiver.recv().await {
        *wakes = None;
        std::future::pending::<()>().await;
    }
}
