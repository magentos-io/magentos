//! The client against a stand-in analytics service: it keeps answers, and
//! answers nothing it could not rely on.

use std::time::Duration;

use chrono::{TimeZone, Utc};
use magentos_analytics_client::AnalyticsClient;
use magentos_contracts::{AnalyticsName, MetricQuery, TimeRange};
use serde_json::json;
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path},
};

fn query() -> MetricQuery {
    MetricQuery {
        metrics: vec![AnalyticsName::new("attempt.success_rate").unwrap()],
        group_by: Vec::new(),
        filters: Vec::new(),
        time: TimeRange {
            from: Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap(),
            to: Utc.with_ymd_and_hms(2026, 11, 8, 0, 0, 0).unwrap(),
            grain: None,
        },
        limit: None,
    }
}

fn answer(lag_seconds: f64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "columns": [{"name": "attempt.success_rate", "kind": "metric", "unit": "ratio"}],
        "rows": [[0.75]],
        "truncated": false,
        "freshness": {"as_of": "2026-11-08T00:00:00Z", "lag_seconds": lag_seconds},
    }))
}

fn client(server: &MockServer) -> AnalyticsClient {
    AnalyticsClient::new(
        Url::parse(&format!("{}/", server.uri())).unwrap(),
        "service-token",
    )
}

#[tokio::test]
async fn an_answer_is_asked_once_per_period() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/analytics/v1/query"))
        .and(header("authorization", "Bearer service-token"))
        .respond_with(answer(0.5))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);

    for _ in 0..3 {
        let result = client
            .query(&query(), Duration::from_secs(60))
            .await
            .unwrap();
        assert_eq!(result.rows, [[json!(0.75)]]);
    }
}

#[tokio::test]
async fn nothing_is_answered_that_could_not_be_relied_on() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(answer(600.0))
        .mount(&server)
        .await;
    assert!(
        client(&server)
            .query(&query(), Duration::from_secs(60))
            .await
            .is_none(),
        "ingestion ten minutes behind"
    );

    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    assert!(
        client(&server)
            .query(&query(), Duration::from_secs(60))
            .await
            .is_none()
    );

    let away = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let client = AnalyticsClient::new(
        Url::parse(&format!("http://127.0.0.1:{away}/")).unwrap(),
        "service-token",
    );
    assert!(
        client
            .query(&query(), Duration::from_secs(60))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn an_estimate_is_kept_per_question_and_dropped_when_stale() {
    use magentos_contracts::{EstimateName, EstimateQuery, RepositoryId};
    use wiremock::matchers::query_param;

    let server = MockServer::start().await;
    let repository = uuid::Uuid::new_v4();
    let estimate = |lag: f64| {
        ResponseTemplate::new(200).set_body_json(json!({
            "name": "attempt_duration", "level": "repository",
            "distribution": {"family": "log_normal", "mu": 7.0, "sigma": 0.2},
            "samples": 12, "effective_samples": 9.5, "half_life_days": 14.0,
            "trust": "observed",
            "freshness": {"as_of": "2026-11-08T00:00:00Z", "lag_seconds": lag},
        }))
    };
    Mock::given(method("GET"))
        .and(path("/analytics/v1/estimates/attempt_duration"))
        .and(query_param("repository", repository.to_string()))
        .respond_with(estimate(1.0))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/analytics/v1/estimates/attempt_success"))
        .respond_with(estimate(900.0))
        .mount(&server)
        .await;
    let client = client(&server);
    let query = EstimateQuery {
        repository: Some(RepositoryId(repository)),
        ..EstimateQuery::default()
    };

    for _ in 0..2 {
        let estimate = client
            .estimate(
                EstimateName::AttemptDuration,
                &query,
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        assert_eq!(estimate.samples, 12);
    }
    assert!(
        client
            .estimate(
                EstimateName::AttemptSuccess,
                &query,
                Duration::from_secs(60)
            )
            .await
            .is_none(),
        "fifteen minutes behind"
    );
}
