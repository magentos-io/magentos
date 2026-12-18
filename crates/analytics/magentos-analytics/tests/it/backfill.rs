//! The backfill against a stand-in control plane: it reads every page, applies
//! each event once, and resumes where it stopped.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use chrono::Utc;
use magentos_analytics::{Pipeline, sources::backfill};
use magentos_contracts::{EventEnvelope, ListEventsResponse};
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

fn page(ids: &[i64], has_more: bool, after: i64) -> ResponseTemplate {
    let events: Vec<EventEnvelope> = ids
        .iter()
        .map(|id| {
            EventEnvelope::new(
                *id,
                "io.magentos.test.happened.v1",
                "test",
                Uuid::new_v4(),
                1,
                Utc::now(),
                serde_json::json!({}),
            )
        })
        .collect();
    ResponseTemplate::new(200).set_body_json(ListEventsResponse {
        next_after: ids.last().copied().unwrap_or(after),
        events,
        has_more,
    })
}

async fn mount(server: &MockServer, after: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path("/v1/events"))
        .and(query_param("after", after))
        .and(header("authorization", "Bearer operator"))
        .respond_with(response)
        .mount(server)
        .await;
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_backfill_reads_every_page_and_resumes(pool: PgPool) {
    let server = MockServer::start().await;
    mount(&server, "0", page(&[1, 2], true, 0)).await;
    mount(&server, "2", page(&[3], false, 2)).await;
    mount(&server, "3", page(&[], false, 3)).await;
    let pipeline = Pipeline::new(pool.clone(), Vec::new());
    let api = Url::parse(&format!("{}/", server.uri())).unwrap();

    let first = backfill::run(&pipeline, &api, "operator").await.unwrap();
    assert_eq!((first.read, first.position), (3, 3));

    let again = backfill::run(&pipeline, &api, "operator").await.unwrap();
    assert_eq!(
        (again.read, again.position),
        (0, 3),
        "it resumes at the end"
    );

    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM raw_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(recorded, 3);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_refused_token_stops_the_backfill_without_moving_on(pool: PgPool) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let pipeline = Pipeline::new(pool.clone(), Vec::new());
    let api = Url::parse(&format!("{}/", server.uri())).unwrap();

    assert!(backfill::run(&pipeline, &api, "member").await.is_err());
    let saved: Option<i64> = sqlx::query_scalar("SELECT next_after FROM backfill_state")
        .fetch_optional(&pool)
        .await
        .unwrap();
    assert_eq!(saved, None);
}
