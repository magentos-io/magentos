//! Rollups against a real PostgreSQL: a query reads the same answer from
//! rollups as from facts, whatever is refreshed; the queue counts waiting
//! tasks hour by hour; and the scope guards rollups like facts.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use chrono::{DateTime, Duration, Utc};
use common::{Ids, apply, at, lifecycle, two_projects};
use magentos_analytics::{
    Pipeline,
    auth::Scope,
    engine::{PostgresEngine, QueryEngine},
    projections, rollups, runtime,
    semantic::{Catalog, Rollups, compile_with},
};
use magentos_contracts::{
    AgentId, AnalyticsName, EventEnvelope, Filter, FilterOp, MetricQuery, MetricResult, ProjectId,
    TASK_CLAIMED, TaskClaimed, TaskId, TimeGrain, TimeRange,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

fn name(value: &str) -> AnalyticsName {
    AnalyticsName::new(value).unwrap()
}

/// Queries every metric that adds up from hourly sums can answer.
fn queries() -> Vec<MetricQuery> {
    let rollable = [
        "attempt.started",
        "attempt.ended",
        "attempt.success_rate",
        "change.throughput",
    ];
    let range = |grain| TimeRange {
        from: at(-60),
        to: at(2 * 24 * 60 - 60),
        grain,
    };
    let metrics: Vec<_> = rollable.iter().map(|metric| name(metric)).collect();
    vec![
        MetricQuery {
            metrics: metrics.clone(),
            group_by: Vec::new(),
            filters: Vec::new(),
            time: range(None),
            limit: None,
        },
        MetricQuery {
            metrics: metrics.clone(),
            group_by: vec![name("project")],
            filters: Vec::new(),
            time: range(Some(TimeGrain::Hour)),
            limit: None,
        },
        MetricQuery {
            metrics: vec![name("attempt.ended"), name("attempt.success_rate")],
            group_by: vec![name("outcome"), name("agent")],
            filters: vec![Filter {
                dimension: name("harness"),
                op: FilterOp::In,
                values: vec!["claude-code".to_owned()],
            }],
            time: range(Some(TimeGrain::Day)),
            limit: None,
        },
    ]
}

async fn answer(
    engine: &PostgresEngine,
    query: &MetricQuery,
    scope: Scope,
    rollups: Rollups,
) -> MetricResult {
    let compiled = compile_with(&Catalog::built_in(), query, scope, 1000, rollups).unwrap();
    let mut result = engine.run(&compiled, scope, 1000).await.unwrap();
    // Freshness is read apart from the answer; only the table is compared.
    result.freshness.as_of = None;
    result.freshness.lag_seconds = None;
    result
}

async fn assert_same(engine: &PostgresEngine, stage: &str) {
    for query in queries() {
        let facts = answer(engine, &query, Scope::Deployment, Rollups::Skip).await;
        let rolled = answer(engine, &query, Scope::Deployment, Rollups::Use).await;
        assert!(!facts.rows.is_empty(), "{stage}: {query:?}");
        assert_eq!(rolled, facts, "{stage}: {query:?}");
    }
}

async fn dirty(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM rollup_dirty WHERE source <> 'queue'")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn rollups_answer_like_the_facts_whatever_is_refreshed(pool: PgPool) {
    two_projects(&pool).await;
    let engine = PostgresEngine::new(pool.clone());

    assert!(dirty(&pool).await > 0);
    assert_same(&engine, "nothing refreshed: every hour read from facts").await;

    let refreshed = rollups::refresh(&pool).await.unwrap();
    assert!(refreshed.hours > 0);
    assert_eq!(dirty(&pool).await, 0);
    assert_same(&engine, "all refreshed: every hour read from rollups").await;

    // A third project's events dirty a few hours again.
    let third = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    let events: Vec<_> = lifecycle(&third)
        .into_iter()
        .map(|mut event| {
            event.id = format!("{}-{}", third.project, event.id);
            event
        })
        .collect();
    apply(&pipeline, &events).await;
    assert!(dirty(&pool).await > 0);
    assert_same(&engine, "partly refreshed").await;

    // A rebuild marks every rolled-up hour dirty, and its refresh agrees.
    for projection in pipeline.projections() {
        runtime::rebuild(&pool, projection.as_ref()).await.unwrap();
    }
    assert_same(&engine, "rebuilt, not refreshed").await;
    rollups::refresh(&pool).await.unwrap();
    assert_same(&engine, "rebuilt and refreshed").await;
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn rollups_keep_to_the_callers_project(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    rollups::refresh(&pool).await.unwrap();
    let engine = PostgresEngine::new(pool);
    let query = &queries()[1];
    // Compiled for the whole deployment, so only row-level security limits it.
    let compiled = compile_with(
        &Catalog::built_in(),
        query,
        Scope::Deployment,
        1000,
        Rollups::Use,
    )
    .unwrap();

    let result = engine
        .run(&compiled, Scope::Project(ProjectId(first.project)), 1000)
        .await
        .unwrap();

    assert!(!result.rows.is_empty());
    for row in &result.rows {
        assert_eq!(row[1], json!(first.project.to_string()), "{row:?}");
    }
}

fn hour(offset: i64) -> DateTime<Utc> {
    at(0) - Duration::hours(9) + Duration::hours(offset)
}

/// A task is a dimension of the facts but not of the rollups: asking about one
/// reads its facts, and says the same before and after a refresh.
#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn one_task_is_read_from_its_facts_not_the_rollups(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    rollups::refresh(&pool).await.unwrap();
    let engine = PostgresEngine::new(pool.clone());
    let one = |task: Uuid, group: Vec<AnalyticsName>| MetricQuery {
        metrics: vec![name("attempt.ended")],
        group_by: group,
        filters: vec![Filter {
            dimension: name("task"),
            op: FilterOp::Eq,
            values: vec![task.to_string()],
        }],
        time: TimeRange {
            from: at(-60),
            to: at(2 * 24 * 60 - 60),
            grain: None,
        },
        limit: None,
    };
    for task in [first.task, second.task] {
        let query = one(task, Vec::new());
        let rolled = answer(&engine, &query, Scope::Deployment, Rollups::Use).await;
        let facts = answer(&engine, &query, Scope::Deployment, Rollups::Skip).await;
        assert_eq!(rolled, facts);
        assert!(!facts.rows.is_empty());
    }
    let grouped = one(first.task, vec![name("task")]);
    let result = answer(&engine, &grouped, Scope::Deployment, Rollups::Use).await;
    assert!(
        result
            .rows
            .iter()
            .all(|row| row[0] == json!(first.task.to_string()))
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_queue_counts_tasks_waiting_hour_by_hour(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    let (project, repository, agent) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (early, late, gone) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let event = |id: &str, event_type: &str, aggregate: (&str, Uuid), time, data| {
        let mut event = EventEnvelope::new(1, event_type, aggregate.0, aggregate.1, 1, time, data);
        event.id = id.to_owned();
        event
    };
    let created = |task: Uuid, time: DateTime<Utc>| json!({"id": task, "repository_id": repository, "priority": 1, "created_at": time});
    let events = vec![
        event(
            "1",
            "io.magentos.repository.created.v1",
            ("repository", repository),
            hour(0),
            json!({"id": repository, "project_id": project, "name": "api"}),
        ),
        // Waits from 09:30 to its claim at 11:10.
        event(
            "2",
            "io.magentos.task.created.v1",
            ("task", early),
            hour(9) + Duration::minutes(30),
            created(early, hour(9) + Duration::minutes(30)),
        ),
        event(
            "3",
            TASK_CLAIMED,
            ("task", early),
            hour(11) + Duration::minutes(10),
            serde_json::to_value(TaskClaimed {
                task_id: TaskId(early),
                agent_id: AgentId(agent),
                harness: None,
                model: None,
                lease_epoch: 1,
                expires_at: hour(12),
                repository_id: None,
                project_id: None,
                attempt: Some(1),
            })
            .unwrap(),
        ),
        // Waits from 10:15; its claim is recorded later.
        event(
            "4",
            "io.magentos.task.created.v1",
            ("task", late),
            hour(10) + Duration::minutes(15),
            created(late, hour(10) + Duration::minutes(15)),
        ),
        // Waits from 11:30 until it is deleted at 12:20.
        event(
            "5",
            "io.magentos.task.created.v1",
            ("task", gone),
            hour(11) + Duration::minutes(30),
            created(gone, hour(11) + Duration::minutes(30)),
        ),
        event(
            "6",
            "io.magentos.resource.deleted.v1",
            ("task", gone),
            hour(12) + Duration::minutes(20),
            json!({"resource": "task", "id": gone, "forced": true}),
        ),
    ];
    apply(&pipeline, &events).await;
    rollups::refresh(&pool).await.unwrap();
    let engine = PostgresEngine::new(pool.clone());

    let query = |metric: &str, grain| MetricQuery {
        metrics: vec![name(metric)],
        group_by: Vec::new(),
        filters: Vec::new(),
        time: TimeRange {
            from: hour(8),
            to: hour(14),
            grain,
        },
        limit: None,
    };
    let hourly = answer(
        &engine,
        &query("task.queue_depth_max", Some(TimeGrain::Hour)),
        Scope::Deployment,
        Rollups::Use,
    )
    .await;
    let depths: Vec<_> = hourly.rows.iter().map(|row| row[1].clone()).collect();
    // At the end of 09:00 … 13:00: the series starts when a task first waits.
    assert_eq!(
        depths,
        [json!(1.0), json!(2.0), json!(2.0), json!(1.0), json!(1.0)]
    );

    let average = answer(
        &engine,
        &query("task.queue_depth_avg", None),
        Scope::Deployment,
        Rollups::Use,
    )
    .await;
    assert_eq!(average.rows, [[json!(7.0 / 5.0)]]);

    // A claim recorded late changes the hours it covers, at the next refresh.
    let claimed_late = event(
        "7",
        TASK_CLAIMED,
        ("task", late),
        hour(10) + Duration::minutes(40),
        serde_json::to_value(TaskClaimed {
            task_id: TaskId(late),
            agent_id: AgentId(agent),
            harness: None,
            model: None,
            lease_epoch: 1,
            expires_at: hour(12),
            repository_id: None,
            project_id: None,
            attempt: Some(1),
        })
        .unwrap(),
    );
    apply(&pipeline, &[claimed_late]).await;
    rollups::refresh(&pool).await.unwrap();
    let hourly = answer(
        &engine,
        &query("task.queue_depth_max", Some(TimeGrain::Hour)),
        Scope::Deployment,
        Rollups::Use,
    )
    .await;
    let depths: Vec<_> = hourly.rows.iter().map(|row| row[1].clone()).collect();
    assert_eq!(
        depths,
        [json!(1.0), json!(1.0), json!(1.0), json!(0.0), json!(0.0)]
    );
}
