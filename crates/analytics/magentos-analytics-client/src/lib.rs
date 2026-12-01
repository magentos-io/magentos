//! The analytics service, for the other services: a typed client that never
//! makes its caller depend on analytics.
//!
//! Every answer is optional. [`AnalyticsClient::query`] returns `None` when
//! the service cannot be reached, refuses, or runs further behind than the
//! caller accepts, so the caller falls back to what it does without
//! analytics (docs/adr/0001). Answers are kept for a while, so a caller that
//! asks often, such as a planner every few seconds, asks the service once
//! per period.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use magentos_contracts::{MetricQuery, MetricResult};
use tokio::sync::Mutex;
use url::Url;

/// How long an answer is kept when the caller does not say.
pub const DEFAULT_TTL: Duration = Duration::from_secs(30);
/// How long a request may take before it counts as unanswered.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Calls the analytics service directly, such as `http://analytics:8086`.
pub struct AnalyticsClient {
    http: reqwest::Client,
    base: Url,
    token: String,
    ttl: Duration,
    answers: Mutex<HashMap<String, (Instant, MetricResult)>>,
}

impl AnalyticsClient {
    /// A client of the service at `base`, presenting `token`, an access token
    /// of the identity service the analytics service accepts.
    pub fn new(base: Url, token: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(TIMEOUT)
                .build()
                .expect("a client without custom TLS always builds"),
            base,
            token: token.into(),
            ttl: DEFAULT_TTL,
            answers: Mutex::new(HashMap::new()),
        }
    }

    /// Keeps answers for `ttl` instead of [`DEFAULT_TTL`].
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Answers `query`, or `None` when there is no answer to rely on: the
    /// service cannot be reached or refuses, or its ingestion runs more than
    /// `max_lag` behind the events.
    pub async fn query(&self, query: &MetricQuery, max_lag: Duration) -> Option<MetricResult> {
        let key = serde_json::to_string(query).ok()?;
        if let Some((at, answer)) = self.answers.lock().await.get(&key)
            && at.elapsed() < self.ttl
        {
            return fresh(answer.clone(), max_lag);
        }
        let answer = self.ask(query).await?;
        self.answers
            .lock()
            .await
            .insert(key, (Instant::now(), answer.clone()));
        fresh(answer, max_lag)
    }

    async fn ask(&self, query: &MetricQuery) -> Option<MetricResult> {
        let url = self.base.join("analytics/v1/query").ok()?;
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.token)
            .json(query)
            .send()
            .await
            .inspect_err(|error| tracing::debug!(%error, "analytics is unreachable"))
            .ok()?;
        if !response.status().is_success() {
            tracing::debug!(status = %response.status(), "analytics refused a query");
            return None;
        }
        response.json().await.ok()
    }
}

/// `answer`, unless its ingestion lags more than `max_lag`.
fn fresh(answer: MetricResult, max_lag: Duration) -> Option<MetricResult> {
    let lag = answer.freshness.lag_seconds.unwrap_or_default();
    (lag <= max_lag.as_secs_f64()).then_some(answer)
}
