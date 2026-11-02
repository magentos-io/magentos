//! Version 1 of the public HTTP API.

mod connections;
mod organizations;
mod projects;
mod repositories;
mod tasks;
mod users;

use axum::{Router, routing::post};

use crate::state::AppState;

/// Registers version 1 resources under the `/v1` path prefix.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/connections", post(connections::create::handler))
        .route(
            "/connections/oauth/authorize",
            post(connections::oauth::authorize),
        )
        .route(
            "/connections/oauth/complete",
            post(connections::oauth::complete),
        )
        .route("/organizations", post(organizations::create::handler))
        .route("/users", post(users::create::handler))
        .route("/projects", post(projects::create::handler))
        .route("/repositories", post(repositories::create::handler))
        .route("/tasks", post(tasks::create::handler))
        .route("/tasks/{task_id}/claim", post(tasks::claim::handler))
}
