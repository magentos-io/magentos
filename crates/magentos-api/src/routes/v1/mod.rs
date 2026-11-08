//! Version 1 of the public HTTP API.

mod changes;
mod connections;
mod delete;
mod groups;
mod logs;
mod organizations;
mod projects;
mod repositories;
mod tags;
mod tasks;
mod users;

use axum::{
    Router,
    middleware::from_fn,
    routing::{get, post, put},
};

use crate::{change_context::attribute_changes, state::AppState};

/// Registers version 1 resources under the `/v1` path prefix.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/connections",
            post(connections::create::handler).get(connections::list::handler),
        )
        .route(
            "/connections/{connection_id}",
            get(connections::get::handler).delete(delete::connection),
        )
        .route(
            "/connections/{connection_id}/discover",
            get(connections::discover::handler),
        )
        .route(
            "/connections/{connection_id}/issues",
            get(connections::list_issues::handler),
        )
        .route(
            "/connections/{connection_id}/issue",
            get(connections::get_issue::handler),
        )
        .route(
            "/connections/oauth/authorize",
            post(connections::oauth::authorize),
        )
        .route(
            "/connections/oauth/complete",
            post(connections::oauth::complete),
        )
        .route(
            "/organizations",
            post(organizations::create::handler).get(organizations::list::handler),
        )
        .route(
            "/organizations/{organization_id}",
            get(organizations::get::handler).delete(delete::organization),
        )
        .route(
            "/groups",
            post(groups::create::handler).get(groups::list::handler),
        )
        .route(
            "/groups/{group_id}",
            get(groups::get::handler).delete(delete::group),
        )
        .route("/groups/{group_id}/members", get(groups::members::list))
        .route(
            "/groups/{group_id}/members/{user_id}",
            put(groups::members::add).delete(groups::members::remove),
        )
        .route(
            "/users",
            post(users::create::handler).get(users::list::handler),
        )
        .route(
            "/users/{user_id}",
            get(users::get::handler).delete(delete::user),
        )
        .route(
            "/projects",
            post(projects::create::handler).get(projects::list::handler),
        )
        .route(
            "/projects/{project_id}",
            get(projects::get::handler).delete(delete::project),
        )
        .route(
            "/repositories",
            post(repositories::create::handler).get(repositories::list::handler),
        )
        .route(
            "/repositories/{repository_id}",
            get(repositories::get::handler).delete(delete::repository),
        )
        .route(
            "/repositories/{repository_id}/connection",
            put(repositories::connection::set),
        )
        .route(
            "/tasks",
            post(tasks::create::handler).get(tasks::list::handler),
        )
        .route(
            "/tasks/{task_id}",
            get(tasks::get::handler).delete(delete::task),
        )
        .route("/tree/{resource}/{id}", get(delete::tree))
        .route("/tags/{resource}/{id}", get(tags::list))
        .route(
            "/tags/{resource}/{id}/{key}",
            put(tags::set).delete(tags::remove),
        )
        .route("/tasks/{task_id}/claim", post(tasks::claim::handler))
        .route("/tasks/{task_id}/renew", post(tasks::renew::handler))
        .route("/tasks/{task_id}/release", post(tasks::release::handler))
        .route("/tasks/{task_id}/changes", post(changes::propose::handler))
        .route("/changes/{change_id}", get(changes::get::handler))
        .route("/logs", get(logs::list))
        .route("/logs/{entry_id}", get(logs::get))
        .route("/logs/{resource}/{id}", get(logs::resource))
        .route_layer(from_fn(attribute_changes))
}
