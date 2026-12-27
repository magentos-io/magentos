//! Estimates: distributions drawn from the narrowest scope with enough
//! facts, observed facts only for decisions, within the caller's projects.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use common::{Ids, apply, apply_reports, at, lifecycle, reports};
use magentos_analytics::{AppState, Pipeline, pricing, projections, router};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::ProjectId;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn get(app: &Router, path: &str, token: &str) -> (StatusCode, Value) {
    let request = Request::get(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Six tasks of one agent on one repository: each a 15-minute attempt that
/// lapses, then a 20-minute one whose change is integrated.
async fn six_tasks(pipeline: &Pipeline) -> Ids {
    let shared = Ids::new();
    for _ in 0..6 {
        let ids = Ids {
            task: Uuid::new_v4(),
            change: Uuid::new_v4(),
            ..shared
        };
        let events: Vec<_> = lifecycle(&ids)
            .into_iter()
            .map(|mut event| {
                event.id = format!("{}-{}", ids.task, event.id);
                event
            })
            .collect();
        apply(pipeline, &events).await;
        apply_reports(pipeline, &ids, &reports(&ids)).await;
    }
    shared
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_estimate_widens_until_it_has_enough_facts(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    let ids = six_tasks(&pipeline).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let operator = issuer.operator_token();
    let path = |name: &str, agent: Uuid| {
        format!(
            "/analytics/v1/estimates/{name}?project={}&repository={}&agent={agent}",
            ids.project, ids.repository
        )
    };

    let (status, body) = get(&app, &path("attempt_duration", ids.agent), &operator).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["level"], "agent_repository");
    assert_eq!(body["samples"], 12);
    assert_eq!(body["trust"], "observed");
    let median = body["distribution"]["mu"].as_f64().unwrap().exp();
    let expected = (900.0_f64 * 1200.0).sqrt();
    assert!((median - expected).abs() / expected < 0.01, "{median}");
    assert_eq!(body["distribution"]["family"], "log_normal");

    let (_, body) = get(&app, &path("attempt_success", ids.agent), &operator).await;
    let (alpha, beta) = (
        body["distribution"]["alpha"].as_f64().unwrap(),
        body["distribution"]["beta"].as_f64().unwrap(),
    );
    assert!((alpha / (alpha + beta) - 0.5).abs() < 0.01, "{body}");

    // Another agent has no fact of its own on the repository.
    let (_, body) = get(&app, &path("attempt_duration", Uuid::new_v4()), &operator).await;
    assert_eq!(body["level"], "repository");
    let (_, body) = get(
        &app,
        &format!(
            "/analytics/v1/estimates/attempt_duration?repository={}",
            Uuid::new_v4()
        ),
        &operator,
    )
    .await;
    assert_eq!(
        (body["level"].as_str(), body["samples"].as_u64()),
        (Some("all"), Some(12))
    );

    let (status, _) = get(&app, "/analytics/v1/estimates/attempt_mood", &operator).await;
    assert!(status.is_client_error());
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn reports_feed_cost_but_never_what_decisions_rest_on(pool: PgPool) {
    pricing::install(&pool).await.unwrap();
    let pipeline = Pipeline::new(pool.clone(), projections());
    let ids = six_tasks(&pipeline).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let operator = issuer.operator_token();
    let duration = format!(
        "/analytics/v1/estimates/attempt_duration?repository={}",
        ids.repository
    );
    let (_, before) = get(&app, &duration, &operator).await;

    // A runner claims its harness ran for days.
    let forged: Vec<Value> = (0..20)
        .map(|_| {
            json!({"id": Uuid::new_v4(), "type": "phase", "task_id": ids.task, "lease_epoch": 2,
                   "phase": "harness", "started_at": at(21), "ended_at": at(41 + 60 * 24 * 3),
                   "succeeded": true})
        })
        .collect();
    apply_reports(&pipeline, &ids, &forged).await;

    let (_, after) = get(&app, &duration, &operator).await;
    // Equal but for the weights moving with the clock between the calls.
    for parameter in ["mu", "sigma"] {
        let (before, after) = (
            before["distribution"][parameter].as_f64().unwrap(),
            after["distribution"][parameter].as_f64().unwrap(),
        );
        assert!(
            (before - after).abs() < 1e-6,
            "{parameter}: the estimate ignores reports"
        );
    }
    assert_eq!(before["samples"], after["samples"]);

    let (status, body) = get(
        &app,
        &format!(
            "/analytics/v1/estimates/attempt_cost?repository={}",
            ids.repository
        ),
        &operator,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["trust"], "reported");
    assert_eq!(body["samples"], 6);
    // 1000 input, 200 output, and 5000 cache-read tokens of claude-opus-5-5.
    let median = body["distribution"]["p50"].as_f64().unwrap();
    assert!((median - 0.009).abs() < 1e-9, "{median}");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_agent_estimates_from_its_own_project_only(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    six_tasks(&pipeline).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let stranger = issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()));

    let (status, body) = get(&app, "/analytics/v1/estimates/attempt_duration", &stranger).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["samples"], 0);
    assert_eq!(body["distribution"], Value::Null);
    let (_, body) = get(&app, "/analytics/v1/estimates/attempt_success", &stranger).await;
    assert_eq!(
        body["distribution"],
        json!({"family": "beta", "alpha": 1.0, "beta": 1.0})
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn loops_are_ranked_by_how_their_attempts_ended(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    let ids = six_tasks(&pipeline).await;
    // The attempts whose change was integrated ran `quick`, the rest `standard`.
    sqlx::query(
        "INSERT INTO fact_attempt_loop (task_id, lease_epoch, loop_name, loop_revision, selected_at)
         SELECT task_id, lease_epoch,
                CASE WHEN outcome = 'integrated' THEN 'quick' ELSE 'standard' END, 0, now()
         FROM fact_attempt",
    )
    .execute(&pool)
    .await
    .unwrap();
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let operator = issuer.operator_token();

    let (status, body) = get(
        &app,
        &format!(
            "/analytics/v1/loops/recommend?project={}&repository={}",
            ids.project, ids.repository
        ),
        &operator,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["level"], "repository");
    let loops = body["loops"].as_array().unwrap();
    assert_eq!(loops[0]["name"], "quick");
    assert_eq!(loops[0]["sufficient"], true);
    let chance = |entry: &Value| {
        let (a, b) = (
            entry["alpha"].as_f64().unwrap(),
            entry["beta"].as_f64().unwrap(),
        );
        a / (a + b)
    };
    assert!(chance(&loops[0]) > chance(&loops[1]));

    // A repository with no attempt falls back to everything.
    let (_, body) = get(
        &app,
        &format!(
            "/analytics/v1/loops/recommend?repository={}",
            Uuid::new_v4()
        ),
        &operator,
    )
    .await;
    assert_eq!(body["level"], "all");
}
