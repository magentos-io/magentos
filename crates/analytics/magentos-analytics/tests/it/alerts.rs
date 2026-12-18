//! Alert rules: defined through the API, evaluated against the facts, and
//! announced through the outbox only when they change state.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database. The
//! facts: per project, an attempt lapses at minute 18 after 15 minutes, and
//! the next is integrated at minute 41 after 20.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use common::{at, two_projects};
use magentos_analytics::{AppState, alerts::Evaluator, router, semantic::Catalog};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::{ALERT_FIRED, ALERT_RESOLVED, ProjectId, SLO_BREACHED};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The outbox, in order: each event's type and payload.
async fn outbox(pool: &PgPool) -> Vec<(String, Value)> {
    sqlx::query_as("SELECT event_type, payload FROM outbox ORDER BY position")
        .fetch_all(pool)
        .await
        .unwrap()
}

fn types(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(kind, _)| kind.as_str()).collect()
}

const PATH: &str = "/analytics/v1/alerts";

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_threshold_fires_once_then_resolves(pool: PgPool) {
    two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let operator = issuer.operator_token();
    let rule = |below: f64| {
        json!({
            "name": "attempts.failing", "description": "Too few attempts succeed.",
            "condition": {"kind": "threshold", "metric": "attempt.success_rate", "below": below},
            "window_minutes": 120,
        })
    };
    let (status, body) = call(&app, Method::POST, PATH, &operator, Some(rule(0.9))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _) = call(&app, Method::POST, PATH, &operator, Some(rule(0.9))).await;
    assert_eq!(status, StatusCode::OK, "the same rule again");
    let logged: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT record_key, operation, actor FROM change_log WHERE table_name = 'alert_rules'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(logged.len(), 1, "one version, logged once: {logged:?}");
    assert_eq!(logged[0].1, "alerts.define");
    assert!(logged[0].2.is_some(), "attributed to the operator");

    let evaluator = Evaluator::new(pool.clone(), Catalog::built_in());
    let round = evaluator.evaluate(at(60)).await.unwrap();
    assert_eq!((round.evaluated, round.fired), (1, 1));
    evaluator.evaluate(at(61)).await.unwrap();
    let events = outbox(&pool).await;
    assert_eq!(
        types(&events),
        [ALERT_FIRED],
        "fired once, not on each evaluation"
    );
    assert_eq!(events[0].1["value"], 0.5);
    assert_eq!(events[0].1["metric"], "attempt.success_rate");

    let (_, body) = call(&app, Method::GET, PATH, &operator, None).await;
    let state = &body["rules"][0]["state"];
    assert_eq!(state["firing"], true, "{body}");
    assert_eq!(state["value"], 0.5);

    let (status, body) = call(&app, Method::POST, PATH, &operator, Some(rule(0.4))).await;
    assert_eq!((status, &body["version"]), (StatusCode::CREATED, &json!(2)));
    let round = evaluator.evaluate(at(62)).await.unwrap();
    assert_eq!(
        round.resolved, 1,
        "a new version keeps the state it changes"
    );
    let events = outbox(&pool).await;
    assert_eq!(types(&events), [ALERT_FIRED, ALERT_RESOLVED]);
    assert_eq!(events[1].1["version"], 2);

    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("{PATH}/attempts.failing"),
        &operator,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = call(&app, Method::GET, PATH, &operator, None).await;
    assert_eq!(body["rules"], json!([]));
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("{PATH}/attempts.failing"),
        &operator,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(evaluator.evaluate(at(63)).await.unwrap().evaluated, 0);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_burn_rate_needs_the_short_window_burning_too(pool: PgPool) {
    two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let slo = json!({
        "name": "attempts.slo", "description": "95% of attempts succeed.",
        "condition": {"kind": "burn_rate", "metric": "attempt.success_rate",
                      "objective": 0.95, "factor": 14.4},
        "window_minutes": 60,
    });
    let (status, body) = call(
        &app,
        Method::POST,
        PATH,
        &issuer.operator_token(),
        Some(slo),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let evaluator = Evaluator::new(pool.clone(), Catalog::built_in());
    // Only the lapsed attempts ended, the last five minutes included: the
    // budget burns 20 times too fast over both windows.
    assert_eq!(evaluator.evaluate(at(21)).await.unwrap().fired, 1);
    let events = outbox(&pool).await;
    assert_eq!(types(&events), [ALERT_FIRED, SLO_BREACHED]);
    let breach = &events[1].1;
    assert_eq!(breach["good_ratio"], 0.0);
    assert!(
        (breach["burn_rate"].as_f64().unwrap() - 20.0).abs() < 1e-9,
        "{breach}"
    );

    // Over the hour half failed, still too fast, but the last five minutes
    // only succeeded: the spike is over.
    assert_eq!(evaluator.evaluate(at(42)).await.unwrap().resolved, 1);
    assert_eq!(
        types(&outbox(&pool).await),
        [ALERT_FIRED, SLO_BREACHED, ALERT_RESOLVED]
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_baseline_fires_on_a_large_enough_change(pool: PgPool) {
    two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let rule = |name: &str, change: f64| {
        json!({
            "name": name, "description": "Attempts slow down.",
            "condition": {"kind": "baseline", "metric": "attempt.duration_p50",
                          "baseline_days": 1, "change": change},
            "window_minutes": 20,
        })
    };
    for (name, change) in [
        ("slower.a_quarter", 0.25),
        ("slower.a_half", 0.5),
        ("faster", -0.25),
    ] {
        let (status, body) = call(
            &app,
            Method::POST,
            PATH,
            &issuer.operator_token(),
            Some(rule(name, change)),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    // The last 20 minutes: 20-minute attempts; the day before: 15-minute.
    let round = Evaluator::new(pool.clone(), Catalog::built_in())
        .evaluate(at(42))
        .await
        .unwrap();
    assert_eq!((round.evaluated, round.fired), (3, 1));
    let events = outbox(&pool).await;
    assert_eq!(events[0].1["rule"], "slower.a_quarter", "{:?}", events);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn rules_are_checked_scoped_and_kept_to_administrators(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let operator = issuer.operator_token();
    let rule = |project: Option<Uuid>| {
        json!({
            "name": "attempts.failing", "description": "Too few attempts succeed.",
            "condition": {"kind": "threshold", "metric": "attempt.success_rate", "below": 0.9},
            "window_minutes": 120, "project": project,
        })
    };

    let agent = issuer.agent_token(first.agent, ProjectId(first.project));
    let (status, _) = call(&app, Method::POST, PATH, &agent, Some(rule(None))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for (field, value) in [
        ("window_minutes", json!(1)),
        (
            "condition",
            json!({"kind": "threshold", "metric": "attempt.success_rate"}),
        ),
        (
            "condition",
            json!({"kind": "threshold", "metric": "attempt.mood", "above": 1}),
        ),
        (
            "condition",
            json!({"kind": "burn_rate", "metric": "attempt.ended",
                             "objective": 0.9, "factor": 2}),
        ),
        (
            "filters",
            json!([{"dimension": "mood", "op": "eq", "values": ["x"]}]),
        ),
    ] {
        let mut unsound = rule(None);
        unsound[field] = value;
        let (status, body) = call(&app, Method::POST, PATH, &operator, Some(unsound)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
    }

    let (status, body) = call(
        &app,
        Method::POST,
        PATH,
        &operator,
        Some(rule(Some(first.project))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (_, body) = call(&app, Method::GET, PATH, &agent, None).await;
    assert_eq!(body["rules"].as_array().unwrap().len(), 1);
    let other = issuer.agent_token(second.agent, ProjectId(second.project));
    let (_, body) = call(&app, Method::GET, PATH, &other, None).await;
    assert_eq!(
        body["rules"],
        json!([]),
        "another project's rule is not seen"
    );

    Evaluator::new(pool.clone(), Catalog::built_in())
        .evaluate(at(60))
        .await
        .unwrap();
    let events = outbox(&pool).await;
    assert_eq!(events[0].1["project_id"], json!(first.project));
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn estimates_are_published_when_newer_attempts_end(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    assert_eq!(
        magentos_analytics::estimates::publish_updates(&pool)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        magentos_analytics::estimates::publish_updates(&pool)
            .await
            .unwrap(),
        0,
        "nothing new"
    );
    let events = outbox(&pool).await;
    assert_eq!(
        types(&events),
        ["io.magentos.analytics.estimates.updated.v1"; 2]
    );
    let mut projects: Vec<_> = events
        .iter()
        .map(|(_, event)| event["project_id"].clone())
        .collect();
    projects.sort_by_key(ToString::to_string);
    let mut expected = vec![json!(first.project), json!(second.project)];
    expected.sort_by_key(ToString::to_string);
    assert_eq!(projects, expected);
    let estimates = events[0].1["estimates"].as_array().unwrap();
    assert_eq!(estimates.len(), 2);
    assert_eq!(estimates[0]["name"], "attempt_duration");
    assert_eq!(
        estimates[0]["samples"], 2,
        "only the project's own attempts"
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_change_of_the_facts_evaluates_only_short_windows(pool: PgPool) {
    two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let operator = issuer.operator_token();
    for (name, window) in [
        ("attempts.failing.now", 60),
        ("attempts.failing.today", 1440),
    ] {
        let rule = json!({
            "name": name, "description": "Too few attempts succeed.",
            "condition": {"kind": "threshold", "metric": "attempt.success_rate", "below": 0.9},
            "window_minutes": window,
        });
        let (status, body) = call(&app, Method::POST, PATH, &operator, Some(rule)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    let evaluator = Evaluator::new(pool.clone(), Catalog::built_in());
    let round = evaluator.evaluate_short(at(60)).await.unwrap();
    assert_eq!(round.evaluated, 1, "the hour-long rule only");
    let round = evaluator.evaluate(at(60)).await.unwrap();
    assert_eq!(round.evaluated, 2, "the timer evaluates every rule");
}
