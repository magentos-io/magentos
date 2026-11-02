//! Version 1 of the public HTTP API.

mod projects;
mod repositories;
mod tasks;

use axum::{Router, routing::post};

use crate::state::AppState;

/// Registers version 1 resources under the `/v1` path prefix.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/projects", post(projects::create::handler))
        .route("/repositories", post(repositories::create::handler))
        .route("/tasks", post(tasks::create::handler))
        .route("/tasks/{task_id}/claim", post(tasks::claim::handler))
}
