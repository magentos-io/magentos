//! Estimates for callers that decide, such as a planner placing tasks: each
//! a distribution they can sample from, with the samples it rests on.
//!
//! An estimate starts from the narrowest scope the query allows (an agent on
//! a repository) and widens to the repository, the project, then every fact
//! the caller may read, until it has [`MIN_SAMPLES`]. Recent facts count
//! more: a fact weighs half as much every [`HALF_LIFE_DAYS`]. Duration and
//! success rest on observed facts only, since runners are untrusted (ADR
//! 0004); cost rests on reported usage and is for display and budgets.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    Distribution, ESTIMATES_UPDATED, Estimate, EstimateLevel, EstimateName, EstimateQuery,
    EstimatesUpdated, LoopOutcome, LoopRecommendations, ProjectId, Trust,
};
use sqlx::{PgPool, Postgres, QueryBuilder, Transaction};

use crate::{auth::Scope, db, error::AnalyticsError, freshness, outbox};

/// Fewest facts an estimate rests on before it widens its scope.
pub const MIN_SAMPLES: i64 = 5;
/// How fast old facts fade, in days.
pub const HALF_LIFE_DAYS: f64 = 14.0;
/// Least spread a log-normal estimate claims: a handful of identical
/// durations does not make the next one certain.
const MIN_SIGMA: f64 = 0.05;

/// One level's facts, summed.
#[derive(sqlx::FromRow)]
struct Summary {
    samples: i64,
    weight: f64,
    first: Option<f64>,
    second: Option<f64>,
    p10: Option<f64>,
    p50: Option<f64>,
    p90: Option<f64>,
}

/// Publishes [`ESTIMATES_UPDATED`] for each project where an attempt ended
/// since its estimates were last published, with the project's estimates
/// that rest on observed facts. Returns how many projects it published.
pub async fn publish_updates(pool: &PgPool) -> Result<usize, AnalyticsError> {
    let changed: Vec<(uuid::Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT attempt.project_id, max(attempt.ended_at)
         FROM attempts attempt
         LEFT JOIN estimate_publications publication
                ON publication.project_id = attempt.project_id
         WHERE attempt.project_id IS NOT NULL AND attempt.ended_at IS NOT NULL
           AND attempt.trust = 'observed'
           AND (publication.through IS NULL OR attempt.ended_at > publication.through)
         GROUP BY attempt.project_id
         ORDER BY attempt.project_id",
    )
    .fetch_all(pool)
    .await?;
    for (project, through) in &changed {
        let project = ProjectId(*project);
        let query = EstimateQuery {
            project: Some(project),
            ..EstimateQuery::default()
        };
        let mut estimates = Vec::new();
        for name in [EstimateName::AttemptDuration, EstimateName::AttemptSuccess] {
            estimates.push(estimate(pool, Scope::Project(project), name, &query).await?);
        }
        let mut transaction = db::begin_change(pool, "estimates.publish", None).await?;
        let sequence: i64 = sqlx::query_scalar(
            "INSERT INTO estimate_publications (project_id, through, sequence) VALUES ($1, $2, 1)
             ON CONFLICT (project_id) DO UPDATE
             SET through = EXCLUDED.through,
                 sequence = estimate_publications.sequence + 1
             RETURNING sequence",
        )
        .bind(project.0)
        .bind(through)
        .fetch_one(&mut *transaction)
        .await?;
        let event = EstimatesUpdated {
            project_id: project,
            estimates,
        };
        outbox::enqueue(
            &mut transaction,
            ESTIMATES_UPDATED,
            "project",
            project.0,
            sequence,
            &event,
        )
        .await?;
        transaction.commit().await?;
    }
    Ok(changed.len())
}

/// `name` for `query`, as `scope` may see it.
pub async fn estimate(
    pool: &PgPool,
    scope: Scope,
    name: EstimateName,
    query: &EstimateQuery,
) -> Result<Estimate, AnalyticsError> {
    let mut levels = Vec::new();
    if query.agent.is_some() && query.repository.is_some() {
        levels.push(EstimateLevel::AgentRepository);
    }
    if query.repository.is_some() {
        levels.push(EstimateLevel::Repository);
    }
    if query.project.is_some() {
        levels.push(EstimateLevel::Project);
    }
    levels.push(EstimateLevel::All);

    let mut transaction = db::begin_read(pool, scope).await?;
    let mut chosen = None;
    for level in levels {
        let summary = summarize(&mut transaction, name, level, query).await?;
        let enough = summary.samples >= MIN_SAMPLES;
        chosen = Some((level, summary));
        if enough {
            break;
        }
    }
    transaction.commit().await?;
    let (level, summary) = chosen.expect("every query has the widest level");
    Ok(Estimate {
        name,
        level,
        distribution: distribution(name, &summary),
        samples: u64::try_from(summary.samples).unwrap_or_default(),
        effective_samples: summary.weight,
        half_life_days: HALF_LIFE_DAYS,
        trust: match name {
            EstimateName::AttemptCost => Trust::Reported,
            _ => Trust::Observed,
        },
        freshness: freshness::current(pool).await?,
    })
}

fn distribution(name: EstimateName, summary: &Summary) -> Option<Distribution> {
    if summary.samples == 0 || summary.weight <= 0.0 {
        return match name {
            // With no fact, the prior: any chance alike.
            EstimateName::AttemptSuccess => Some(Distribution::Beta {
                alpha: 1.0,
                beta: 1.0,
            }),
            _ => None,
        };
    }
    match name {
        EstimateName::AttemptDuration => {
            let mu = summary.first?;
            let variance = (summary.second? - mu * mu).max(0.0);
            Some(Distribution::LogNormal {
                mu,
                sigma: variance.sqrt().max(MIN_SIGMA),
            })
        }
        EstimateName::AttemptSuccess => Some(Distribution::Beta {
            alpha: 1.0 + summary.first?,
            beta: 1.0 + summary.second?,
        }),
        EstimateName::AttemptCost => Some(Distribution::Empirical {
            mean: summary.first?,
            p10: summary.p10?,
            p50: summary.p50?,
            p90: summary.p90?,
        }),
    }
}

async fn summarize(
    transaction: &mut Transaction<'_, Postgres>,
    name: EstimateName,
    level: EstimateLevel,
    query: &EstimateQuery,
) -> Result<Summary, sqlx::Error> {
    // `x` is the value per attempt, `w` its weight, `ok` its success.
    let facts = match name {
        EstimateName::AttemptDuration | EstimateName::AttemptSuccess => {
            "SELECT ln(GREATEST(duration_seconds, 1)) AS x, outcome = 'integrated' AS ok,
                    ended_at AS at, agent_id, repository_id, project_id
             FROM attempts
             WHERE trust = 'observed' AND ended_at IS NOT NULL AND outcome IS NOT NULL"
        }
        EstimateName::AttemptCost => {
            "SELECT sum(cost_usd) AS x, TRUE AS ok, max(at) AS at,
                    min(agent_id::text)::uuid AS agent_id,
                    min(repository_id::text)::uuid AS repository_id,
                    min(project_id::text)::uuid AS project_id
             FROM usage
             WHERE cost_usd IS NOT NULL
             GROUP BY task_id, lease_epoch"
        }
    };
    let (first, second) = match name {
        EstimateName::AttemptDuration => (
            "sum(w * x) / NULLIF(sum(w), 0)",
            "sum(w * x * x) / NULLIF(sum(w), 0)",
        ),
        EstimateName::AttemptSuccess => {
            ("sum(w) FILTER (WHERE ok)", "sum(w) FILTER (WHERE NOT ok)")
        }
        EstimateName::AttemptCost => ("sum(w * x) / NULLIF(sum(w), 0)", "NULL::float8"),
    };
    let mut sql = QueryBuilder::<Postgres>::new(format!(
        "WITH facts AS ({facts}),
         weighted AS (
             SELECT x, ok, power(0.5, EXTRACT(EPOCH FROM now() - at) / 86400 / "
    ));
    sql.push_bind(HALF_LIFE_DAYS);
    sql.push(")::float8 AS w, agent_id, repository_id, project_id FROM facts WHERE TRUE");
    match level {
        EstimateLevel::AgentRepository => {
            sql.push(" AND agent_id = ")
                .push_bind(query.agent.map(|agent| agent.0))
                .push(" AND repository_id = ")
                .push_bind(query.repository.map(|repository| repository.0));
        }
        EstimateLevel::Repository => {
            sql.push(" AND repository_id = ")
                .push_bind(query.repository.map(|repository| repository.0));
        }
        EstimateLevel::Project => {
            sql.push(" AND project_id = ")
                .push_bind(query.project.map(|project| project.0));
        }
        EstimateLevel::All => {}
    }
    sql.push(format!(
        ")
         SELECT count(*) AS samples, COALESCE(sum(w), 0)::float8 AS weight,
                ({first})::float8 AS first, ({second})::float8 AS second,
                percentile_cont(0.1) WITHIN GROUP (ORDER BY x)::float8 AS p10,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY x)::float8 AS p50,
                percentile_cont(0.9) WITHIN GROUP (ORDER BY x)::float8 AS p90
         FROM weighted"
    ));
    sql.build_query_as().fetch_one(&mut **transaction).await
}

/// How attempts fared under each loop, at the narrowest scope of `query` with
/// [`MIN_SAMPLES`] attempts, most promising first. A loop with fewer attempts
/// than that is listed, not `sufficient`, with a prior that still lets a
/// caller explore it.
pub async fn recommend_loops(
    pool: &PgPool,
    scope: Scope,
    query: &EstimateQuery,
) -> Result<LoopRecommendations, AnalyticsError> {
    let mut levels = Vec::new();
    if query.repository.is_some() {
        levels.push(EstimateLevel::Repository);
    }
    if query.project.is_some() {
        levels.push(EstimateLevel::Project);
    }
    levels.push(EstimateLevel::All);
    let mut transaction = db::begin_read(pool, scope).await?;
    let mut chosen = None;
    for level in levels {
        let mut sql = QueryBuilder::<Postgres>::new(
            "WITH facts AS (
                 SELECT looped.loop_name, attempt.outcome = 'integrated' AS ok,
                        power(0.5, EXTRACT(EPOCH FROM now() - attempt.ended_at) / 86400 / ",
        );
        sql.push_bind(HALF_LIFE_DAYS);
        sql.push(
            ")::float8 AS w
                 FROM fact_attempt_loop looped
                 JOIN attempts attempt
                   ON attempt.task_id = looped.task_id AND attempt.lease_epoch = looped.lease_epoch
                 WHERE attempt.trust = 'observed' AND attempt.ended_at IS NOT NULL
                   AND attempt.outcome IS NOT NULL",
        );
        match level {
            EstimateLevel::Repository => {
                sql.push(" AND attempt.repository_id = ")
                    .push_bind(query.repository.map(|repository| repository.0));
            }
            EstimateLevel::Project => {
                sql.push(" AND attempt.project_id = ")
                    .push_bind(query.project.map(|project| project.0));
            }
            _ => {}
        }
        sql.push(
            ")
             SELECT loop_name, count(*) AS samples,
                    COALESCE(sum(w) FILTER (WHERE ok), 0)::float8 AS wins,
                    COALESCE(sum(w) FILTER (WHERE NOT ok), 0)::float8 AS losses
             FROM facts GROUP BY loop_name",
        );
        let rows: Vec<(String, i64, f64, f64)> =
            sql.build_query_as().fetch_all(&mut *transaction).await?;
        let total: i64 = rows.iter().map(|row| row.1).sum();
        chosen = Some((level, rows));
        if total >= MIN_SAMPLES {
            break;
        }
    }
    transaction.commit().await?;
    let (level, rows) = chosen.expect("every query has the widest level");
    let mut loops: Vec<LoopOutcome> = rows
        .into_iter()
        .map(|(name, samples, wins, losses)| LoopOutcome {
            name,
            samples: u64::try_from(samples).unwrap_or_default(),
            alpha: 1.0 + wins,
            beta: 1.0 + losses,
            sufficient: samples >= MIN_SAMPLES,
        })
        .collect();
    loops.sort_by(|a, b| {
        (b.alpha / (b.alpha + b.beta))
            .total_cmp(&(a.alpha / (a.alpha + a.beta)))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(LoopRecommendations {
        level,
        loops,
        freshness: freshness::current(pool).await?,
    })
}
