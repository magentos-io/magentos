use std::{env, net::SocketAddr};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use magentos_contracts::{
    ClaimTaskRequest, CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, TaskId,
    validate_git_sha, validate_required,
};
use magentos_storage::{StorageError, Store};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use thiserror::Error;
use tower_http::{
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[derive(Clone)]
struct AppState {
    store: Store,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "magentos_api=debug,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let database_url = env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let bind_address = env::var("MAGENTOS_BIND_ADDRESS")
        .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
        .parse::<SocketAddr>()
        .expect("MAGENTOS_BIND_ADDRESS must be a socket address");

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await
        .expect("database connection must succeed");
    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("database migrations must succeed");
    let state = AppState {
        store: Store::new(pool),
    };

    let app = Router::new()
        .route("/healthz", get(health))
        .route("/readyz", get(ready))
        .route("/v1/projects", post(create_project))
        .route("/v1/repositories", post(create_repository))
        .route("/v1/tasks", post(create_task))
        .route("/v1/tasks/{task_id}/claim", post(claim_task))
        .with_state(state)
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(bind_address)
        .await
        .expect("server must bind configured address");
    tracing::info!(%bind_address, "Magentos API listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server must run");
}

async fn health() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn ready(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    state.store.check_ready().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_project(
    State(state): State<AppState>,
    Json(request): Json<CreateProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let project = state.store.create_project(request).await?;
    Ok((StatusCode::CREATED, Json(project)))
}

async fn create_repository(
    State(state): State<AppState>,
    Json(request): Json<CreateRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let repository = state.store.create_repository(request).await?;
    Ok((StatusCode::CREATED, Json(repository)))
}

async fn create_task(
    State(state): State<AppState>,
    Json(request): Json<CreateTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("title", &request.title).map_err(ApiError::validation)?;
    validate_git_sha(&request.base_sha).map_err(ApiError::validation)?;
    let task = state.store.create_task(request).await?;
    Ok((StatusCode::CREATED, Json(task)))
}

async fn claim_task(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    headers: HeaderMap,
    Json(request): Json<ClaimTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let idempotency_key = require_idempotency_key(&headers)?;
    let lease = state
        .store
        .claim_task(task_id, request, idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(lease)))
}

fn require_idempotency_key(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::Validation("Idempotency-Key header is required".to_owned()))
}

#[derive(Debug, Error)]
enum ApiError {
    #[error("{0}")]
    Validation(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::Validation(_) | Self::Storage(StorageError::InvalidLeaseDuration) => {
                (StatusCode::BAD_REQUEST, "VALIDATION_FAILED")
            }
            Self::Storage(StorageError::TaskNotFound) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Storage(StorageError::TaskAlreadyClaimed | StorageError::TaskNotClaimable) => {
                (StatusCode::CONFLICT, "CONFLICT")
            }
            Self::Storage(StorageError::IdempotencyKeyReused) => {
                (StatusCode::CONFLICT, "IDEMPOTENCY_KEY_REUSED")
            }
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
        };
        let body = Json(json!({
            "code": code,
            "message": self.to_string(),
            "retryable": status.is_server_error(),
        }));
        (status, body).into_response()
    }
}

impl ApiError {
    fn validation(error: impl std::fmt::Display) -> Self {
        Self::Validation(error.to_string())
    }
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c()
        .await
        .expect("failed to install Ctrl+C handler");
}
