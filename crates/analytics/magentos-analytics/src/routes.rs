//! The HTTP API, under [`PATH_PREFIX`], which the control plane's API
//! forwards to this service unchanged.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    response::{
        IntoResponse,
        sse::{KeepAlive, Sse},
    },
    routing::{delete, get, post},
};
use magentos_auth_token::Authenticator;
use magentos_contracts::{
    AlertRuleSpec, AnalyticsName, DefineMetricRequest, EstimateName, EstimateQuery, MetricQuery,
    PriceDefinition, ReportEventsRequest, validate_metric_query,
};
use sqlx::PgPool;

use crate::{
    alerts,
    auth::Caller,
    auth::Scope,
    defined,
    engine::{PostgresEngine, QueryEngine},
    error::AnalyticsError,
    estimates, freshness, ingest,
    live::LiveFeed,
    otlp,
    pipeline::Pipeline,
    pricing, projections,
    semantic::{Catalog, compile},
};

/// Every route starts with it.
pub const PATH_PREFIX: &str = "/analytics";

/// How often a quiet live stream sends a comment, so proxies keep it open.
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// What the handlers share.
#[derive(Clone)]
pub struct AppState {
    /// The analytics database.
    pub pool: PgPool,
    /// Checks callers' tokens.
    pub authenticator: Arc<Authenticator>,
    /// The metrics queries may name.
    pub catalog: Arc<Catalog>,
    /// Answers queries.
    pub engine: Arc<dyn QueryEngine>,
    /// Records what runners report.
    pub pipeline: Pipeline,
    /// Planned cost a metric defined through the API may reach.
    pub definition_budget: f64,
    /// Wakes the live streams.
    pub live: LiveFeed,
}

impl AppState {
    /// The state of a service over `pool`, with the built-in metrics.
    pub fn new(pool: PgPool, authenticator: Arc<Authenticator>) -> Self {
        Self {
            engine: Arc::new(PostgresEngine::new(pool.clone())),
            pipeline: Pipeline::new(pool.clone(), projections()),
            definition_budget: defined::DEFAULT_BUDGET,
            // Streams end only with their lifetime until `with_live`.
            live: LiveFeed::new(pool.clone(), tokio::sync::watch::channel(false).1),
            pool,
            authenticator,
            catalog: Arc::new(Catalog::built_in()),
        }
    }

    /// Metrics defined through the API may plan to cost `budget` at most.
    pub fn with_definition_budget(mut self, budget: f64) -> Self {
        self.definition_budget = budget;
        self
    }

    /// Live streams are woken by `live`, and end when its shutdown comes.
    pub fn with_live(mut self, live: LiveFeed) -> Self {
        self.live = live;
        self
    }

    /// Queries name the metrics of `catalog` instead.
    pub fn with_catalog(mut self, catalog: Catalog) -> Self {
        self.catalog = Arc::new(catalog);
        self
    }
}

impl FromRef<AppState> for Arc<Authenticator> {
    fn from_ref(state: &AppState) -> Self {
        state.authenticator.clone()
    }
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(&format!("{PATH_PREFIX}/healthz"), get(healthz))
        .route(&format!("{PATH_PREFIX}/readyz"), get(readyz))
        .route(&format!("{PATH_PREFIX}/v1/freshness"), get(freshness))
        .route(
            &format!("{PATH_PREFIX}/v1/metrics"),
            get(metrics).post(define_metric),
        )
        .route(&format!("{PATH_PREFIX}/v1/query"), post(query))
        .route(&format!("{PATH_PREFIX}/v1/live"), get(live))
        .route(&format!("{PATH_PREFIX}/v1/events"), post(report))
        .route(
            &format!("{PATH_PREFIX}/v1/estimates/{{name}}"),
            get(estimate),
        )
        .route(
            &format!("{PATH_PREFIX}/v1/loops/recommend"),
            get(recommend_loops),
        )
        .route(
            &format!("{PATH_PREFIX}/v1/prices"),
            get(prices).post(define_price),
        )
        .route(
            &format!("{PATH_PREFIX}/v1/otlp/v1/metrics"),
            post(otlp_metrics),
        )
        .route(
            &format!("{PATH_PREFIX}/v1/alerts"),
            get(alert_rules).post(define_alert),
        )
        .route(
            &format!("{PATH_PREFIX}/v1/alerts/{{name}}"),
            delete(remove_alert),
        )
        .with_state(state)
}

/// OpenTelemetry metric points from an agent, in OTLP's JSON encoding.
async fn otlp_metrics(
    State(state): State<AppState>,
    caller: Caller,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, AnalyticsError> {
    let json = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !json {
        let body = serde_json::json!({
            "code": "UNSUPPORTED_MEDIA_TYPE",
            "message": "send OTLP in its JSON encoding (application/json)",
            "retryable": false,
        });
        return Ok((StatusCode::UNSUPPORTED_MEDIA_TYPE, Json(body)).into_response());
    }
    let request: otlp::ExportRequest = serde_json::from_slice(&body).map_err(|error| {
        AnalyticsError::Malformed(format!("not an OTLP metrics export: {error}"))
    })?;
    let answer = otlp::receive(&state.pipeline, &caller, &request).await?;
    Ok(Json(answer).into_response())
}

/// Only administrators and the operator change alert rules.
fn may_define_alerts(caller: &Caller) -> Result<(), AnalyticsError> {
    if caller.scope == Scope::Deployment {
        Ok(())
    } else {
        Err(AnalyticsError::Forbidden(
            "only administrators and the operator define alert rules".to_owned(),
        ))
    }
}

/// The alert rules the caller may see, and where each stands.
async fn alert_rules(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(alerts::list(&state.pool, caller.scope).await?))
}

/// Defines an alert rule, or a new version of one.
async fn define_alert(
    State(state): State<AppState>,
    caller: Caller,
    Json(spec): Json<AlertRuleSpec>,
) -> Result<impl IntoResponse, AnalyticsError> {
    may_define_alerts(&caller)?;
    let (rule, added) =
        alerts::define(&state.pool, &state.catalog, &caller.claims.sub, spec).await?;
    let status = if added {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(rule)))
}

/// Removes an alert rule, answering it as it was.
async fn remove_alert(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<AnalyticsName>,
) -> Result<impl IntoResponse, AnalyticsError> {
    may_define_alerts(&caller)?;
    Ok(Json(
        alerts::remove(&state.pool, &caller.claims.sub, &name).await?,
    ))
}

/// Alive: the process answers.
async fn healthz() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

/// Ready: the database answers too.
async fn readyz(State(state): State<AppState>) -> impl IntoResponse {
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => StatusCode::NO_CONTENT,
        Err(error) => {
            tracing::warn!(%error, "the analytics database is unreachable");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

/// How current the facts are.
async fn freshness(
    State(state): State<AppState>,
    _caller: Caller,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(freshness::current(&state.pool).await?))
}

/// Every metric a query may name.
async fn metrics(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, AnalyticsError> {
    let catalog = defined::catalog(&state.catalog, &state.pool, caller.scope).await?;
    Ok(Json(catalog.describe()))
}

/// Defines a metric, or a new version of one (administrators and the
/// operator).
async fn define_metric(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<DefineMetricRequest>,
) -> Result<impl IntoResponse, AnalyticsError> {
    if caller.scope != Scope::Deployment {
        return Err(AnalyticsError::Forbidden(
            "only administrators and the operator define metrics".to_owned(),
        ));
    }
    let (metric, added) = defined::define(
        &state.pool,
        &state.catalog,
        state.definition_budget,
        &caller.claims.sub,
        request,
    )
    .await?;
    let status = if added {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(metric)))
}

/// What an agent's runner reports about its attempts.
async fn report(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<ReportEventsRequest>,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(
        ingest::report(&state.pool, &state.pipeline, &caller, request).await?,
    ))
}

async fn estimate(
    State(state): State<AppState>,
    caller: Caller,
    Path(name): Path<EstimateName>,
    Query(query): Query<EstimateQuery>,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(
        estimates::estimate(&state.pool, caller.scope, name, &query).await?,
    ))
}

async fn recommend_loops(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<EstimateQuery>,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(
        estimates::recommend_loops(&state.pool, caller.scope, &query).await?,
    ))
}

async fn prices(
    State(state): State<AppState>,
    _caller: Caller,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(pricing::list(&state.pool).await?))
}

async fn define_price(
    State(state): State<AppState>,
    caller: Caller,
    Json(price): Json<PriceDefinition>,
) -> Result<impl IntoResponse, AnalyticsError> {
    if caller.scope != Scope::Deployment {
        return Err(AnalyticsError::Forbidden(
            "only administrators and the operator define prices".to_owned(),
        ));
    }
    let price = pricing::define(&state.pool, &caller.claims.sub, price).await?;
    Ok((StatusCode::CREATED, Json(price)))
}

/// What is going on now, within the caller's projects, as server-sent
/// events: a snapshot when the stream opens, then one whenever it changes.
async fn live(State(state): State<AppState>, caller: Caller) -> impl IntoResponse {
    let events = state.live.stream(caller.scope);
    (
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    )
}

/// Metrics by dimensions over time, limited to the caller's projects.
async fn query(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<MetricQuery>,
) -> Result<impl IntoResponse, AnalyticsError> {
    let limit = validate_metric_query(&request)?;
    let catalog = defined::catalog(&state.catalog, &state.pool, caller.scope).await?;
    let compiled = compile(&catalog, &request, caller.scope, limit)?;
    Ok(Json(
        state.engine.run(&compiled, caller.scope, limit).await?,
    ))
}
