//! Version 1 of the public HTTP API.

mod access;
mod agents;
mod attempts;
mod catalog;
mod changes;
mod connections;
mod delete;
mod documents;
mod environments;
mod events;
mod features;
mod groups;
mod guardrails;
mod instructions;
mod kits;
mod limits;
mod logs;
mod me;
mod operations;
mod organizations;
mod projects;
mod repositories;
mod roles;
mod runner_hosts;
mod secrets;
mod signals;
mod skills;
mod sync_links;
mod tags;
mod tasks;
mod tenants;
mod users;
mod verification;

use axum::{
    Router,
    middleware::from_fn_with_state,
    routing::{delete, get, patch, post, put},
};

use crate::{auth::authenticate, state::AppState};

/// Registers version 1 resources under the `/v1` path prefix, each behind
/// authentication and the route policy.
pub(crate) fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/connections",
            post(connections::create::handler).get(connections::list::handler),
        )
        .route(
            "/connections/{connection_id}",
            get(connections::get::handler)
                .patch(catalog::rename_connection)
                .delete(delete::connection),
        )
        .route(
            "/connections/{connection_id}/discover",
            get(connections::discover::handler),
        )
        .route(
            "/connections/{connection_id}/issues",
            get(connections::list_issues::handler).post(connections::create_issue::handler),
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
            "/connections/oauth/device",
            post(connections::oauth::start_device),
        )
        .route(
            "/connections/oauth/device/poll",
            post(connections::oauth::poll_device),
        )
        .route("/tenants", post(tenants::create).get(tenants::list))
        .route("/tenants/{tenant_id}", get(tenants::get))
        .route(
            "/organizations",
            post(organizations::create::handler).get(organizations::list::handler),
        )
        .route(
            "/organizations/{organization_id}",
            get(organizations::get::handler)
                .patch(catalog::rename_organization)
                .delete(delete::organization),
        )
        .route(
            "/groups",
            post(groups::create::handler).get(groups::list::handler),
        )
        .route(
            "/groups/{group_id}",
            get(groups::get::handler)
                .patch(catalog::rename_group)
                .delete(delete::group),
        )
        .route("/groups/{group_id}/move", post(catalog::move_group))
        .route("/groups/{group_id}/members", get(groups::members::list))
        .route(
            "/groups/{group_id}/members/{user_id}",
            put(groups::members::add).delete(groups::members::remove),
        )
        .route("/users", get(users::list::handler))
        .route(
            "/users/{user_id}",
            get(users::get::handler).delete(delete::user),
        )
        .route(
            "/documents/proposals/{proposal_id}/answer",
            post(documents::answer),
        )
        .route("/blueprints", get(documents::blueprints))
        .route("/loops/preview", get(documents::preview_loop))
        .route("/features/materialize", post(features::materialize))
        .route("/features/{name}/answer", post(features::answer))
        .route("/documents/{kind}", get(documents::list))
        .route("/documents/{kind}/proposals", get(documents::proposals))
        .route(
            "/documents/{kind}/{name}",
            get(documents::get).put(documents::save),
        )
        .route("/documents/{kind}/{name}/layers", get(documents::layers))
        .route(
            "/documents/{kind}/{name}/revisions",
            get(documents::revisions),
        )
        .route(
            "/documents/{kind}/{name}/revisions/{revision}",
            get(documents::revision),
        )
        .route("/documents/{kind}/{name}/diff", get(documents::diff))
        .route(
            "/documents/{kind}/{name}/rollback",
            post(documents::rollback),
        )
        .route(
            "/documents/{kind}/{name}/status",
            post(documents::set_status),
        )
        .route(
            "/documents/{kind}/{name}/proposals",
            post(documents::propose),
        )
        .route("/kits/catalog", get(kits::catalog))
        .route("/kits/reload", post(kits::reload))
        .route(
            "/kits/settings",
            get(kits::get_settings).put(kits::set_settings),
        )
        .route("/kits/layers", get(kits::layers))
        .route(
            "/kits/images",
            get(kits::list_images).post(kits::request_image),
        )
        .route("/kits/images/claim", post(kits::claim_image))
        .route("/kits/images/{image_id}", get(kits::get_image))
        .route("/kits/images/{image_id}/report", post(kits::report_image))
        .route("/kits/profile", post(kits::profile))
        .route("/access/capabilities", get(access::capabilities))
        .route("/access/can", post(access::can))
        .route(
            "/access/grants",
            get(access::list_grants).post(access::grant),
        )
        .route(
            "/access/grants/{grant_id}",
            axum::routing::delete(access::revoke),
        )
        .route(
            "/access/requests",
            get(access::list_requests).post(access::request),
        )
        .route("/access/requests/{request_id}", get(access::get_request))
        .route("/access/requests/{request_id}/answer", post(access::answer))
        .route(
            "/access/delegation",
            get(access::get_delegation).put(access::set_delegation),
        )
        .route(
            "/guardrails/{scope}/{id}",
            get(guardrails::get).put(guardrails::set),
        )
        .route(
            "/verification/{scope}/{id}",
            get(verification::get).put(verification::set),
        )
        .route(
            "/verification/{scope}/{id}/effective",
            get(verification::effective),
        )
        .route("/guardrails/validate", post(guardrails::validate))
        .route("/guardrails/simulate", post(guardrails::simulate))
        .route(
            "/projects",
            post(projects::create::handler).get(projects::list::handler),
        )
        .route(
            "/projects/{project_id}",
            get(projects::get::handler)
                .patch(projects::update::handler)
                .delete(delete::project),
        )
        .route(
            "/projects/{project_id}/placement-policy",
            get(projects::placement::get).put(projects::placement::set),
        )
        .route(
            "/projects/{project_id}/placement/simulate",
            post(projects::placement::simulate),
        )
        .route(
            "/projects/{project_id}/move",
            get(catalog::preview_project_move).post(catalog::move_project),
        )
        .route(
            "/repositories",
            post(repositories::create::handler).get(repositories::list::handler),
        )
        .route(
            "/repositories/{repository_id}",
            get(repositories::get::handler)
                .patch(repositories::update::handler)
                .delete(delete::repository),
        )
        .route(
            "/repositories/{repository_id}/move",
            get(catalog::preview_repository_move).post(catalog::move_repository),
        )
        .route(
            "/repositories/{repository_id}/head",
            get(repositories::head::handler),
        )
        .route(
            "/repositories/{repository_id}/tree",
            get(repositories::code::tree),
        )
        .route(
            "/repositories/{repository_id}/file",
            get(repositories::code::file),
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
            get(tasks::get::handler)
                .patch(tasks::update::handler)
                .delete(delete::task),
        )
        .route("/me", get(me::handler))
        .route(
            "/me/preferences",
            get(me::get_preferences).put(me::put_preferences),
        )
        .route("/tree/{resource}/{id}", get(delete::tree))
        .route("/tags/{resource}/{id}", get(tags::list))
        .route(
            "/tags/{resource}/{id}/{key}",
            put(tags::set).delete(tags::remove),
        )
        .route("/tasks/next", post(tasks::next::handler))
        .route("/tasks/{task_id}/claim", post(tasks::claim::handler))
        .route("/tasks/{task_id}/renew", post(tasks::renew::handler))
        .route("/tasks/{task_id}/secrets", get(tasks::secrets::handler))
        .route(
            "/tasks/{task_id}/environment",
            get(tasks::environment::handler),
        )
        .route("/tasks/{task_id}/parcel", get(tasks::parcel::handler))
        .route(
            "/tasks/{task_id}/environment/changes",
            post(environments::propose_change),
        )
        .route(
            "/environment-changes/{change_id}/approve",
            post(environments::approve_change),
        )
        .route(
            "/environment-changes/{change_id}/reject",
            post(environments::reject_change),
        )
        .route("/tasks/{task_id}/skills", get(skills::task_skills))
        .route(
            "/tasks/{task_id}/instructions",
            get(instructions::task_instructions),
        )
        .route(
            "/organizations/{organization_id}/instructions",
            get(instructions::list).post(instructions::create),
        )
        .route("/instructions/effective", get(instructions::effective))
        .route(
            "/instructions/{instruction_id}",
            get(instructions::get)
                .put(instructions::update)
                .delete(instructions::delete),
        )
        .route(
            "/instructions/{instruction_id}/scan",
            get(instructions::scan),
        )
        .route(
            "/instructions/{instruction_id}/approve",
            post(instructions::approve),
        )
        .route(
            "/instructions/{instruction_id}/assignments",
            get(instructions::assignments).post(instructions::assign),
        )
        .route(
            "/instructions/{instruction_id}/assignments/{scope}/{scope_id}",
            axum::routing::delete(instructions::unassign),
        )
        .route(
            "/organizations/{organization_id}/skills",
            get(skills::list).post(skills::create),
        )
        .route(
            "/organizations/{organization_id}/skills/import",
            post(skills::import),
        )
        .route(
            "/skills/{skill_id}",
            get(skills::get).put(skills::update).delete(skills::delete),
        )
        .route("/skills/{skill_id}/scan", get(skills::scan))
        .route("/skills/{skill_id}/approve", post(skills::approve))
        .route(
            "/skills/{skill_id}/assignments",
            get(skills::assignments).post(skills::assign),
        )
        .route(
            "/skills/{skill_id}/assignments/{scope}/{scope_id}",
            axum::routing::delete(skills::unassign),
        )
        .route(
            "/organizations/{organization_id}/secrets",
            get(secrets::list),
        )
        .route(
            "/organizations/{organization_id}/secrets/{name}",
            put(secrets::set).delete(secrets::delete),
        )
        .route("/users/{user_id}/secrets", get(secrets::list))
        .route(
            "/users/{user_id}/secrets/{name}",
            put(secrets::set).delete(secrets::delete),
        )
        .route("/projects/{project_id}/secrets", get(secrets::list))
        .route(
            "/projects/{project_id}/secrets/{name}",
            put(secrets::set).delete(secrets::delete),
        )
        .route("/repositories/{repository_id}/secrets", get(secrets::list))
        .route(
            "/repositories/{repository_id}/secrets/{name}",
            put(secrets::set).delete(secrets::delete),
        )
        .route(
            "/organizations/{organization_id}/environments",
            get(environments::list),
        )
        .route(
            "/organizations/{organization_id}/environments/{name}",
            put(environments::put).delete(environments::delete),
        )
        .route(
            "/organizations/{organization_id}/environments/{name}/history",
            get(environments::history),
        )
        .route(
            "/organizations/{organization_id}/environments/{name}/history/{revision}",
            get(environments::revision),
        )
        .route(
            "/organizations/{organization_id}/environments/{name}/rollback",
            post(environments::rollback),
        )
        .route(
            "/organizations/{organization_id}/environment-changes",
            get(environments::list_changes),
        )
        .route(
            "/organizations/{organization_id}/sync-links",
            get(sync_links::list).post(sync_links::create),
        )
        .route(
            "/organizations/{organization_id}/sync-links/{link_id}",
            delete(sync_links::delete),
        )
        .route(
            "/organizations/{organization_id}/sync-links/{link_id}/plan",
            post(sync_links::plan),
        )
        .route(
            "/organizations/{organization_id}/sync-links/{link_id}/run",
            post(sync_links::run),
        )
        .route(
            "/organizations/{organization_id}/variables",
            get(environments::list_variables),
        )
        .route(
            "/organizations/{organization_id}/variables/{name}",
            put(environments::set_variable).delete(environments::delete_variable),
        )
        .route("/users/{user_id}/environments", get(environments::list))
        .route(
            "/users/{user_id}/environments/{name}",
            put(environments::put).delete(environments::delete),
        )
        .route(
            "/users/{user_id}/environments/{name}/history",
            get(environments::history),
        )
        .route(
            "/users/{user_id}/environments/{name}/history/{revision}",
            get(environments::revision),
        )
        .route(
            "/users/{user_id}/environments/{name}/rollback",
            post(environments::rollback),
        )
        .route(
            "/users/{user_id}/environment-changes",
            get(environments::list_changes),
        )
        .route(
            "/users/{user_id}/sync-links",
            get(sync_links::list).post(sync_links::create),
        )
        .route(
            "/users/{user_id}/sync-links/{link_id}",
            delete(sync_links::delete),
        )
        .route(
            "/users/{user_id}/sync-links/{link_id}/plan",
            post(sync_links::plan),
        )
        .route(
            "/users/{user_id}/sync-links/{link_id}/run",
            post(sync_links::run),
        )
        .route(
            "/users/{user_id}/variables",
            get(environments::list_variables),
        )
        .route(
            "/users/{user_id}/variables/{name}",
            put(environments::set_variable).delete(environments::delete_variable),
        )
        .route(
            "/projects/{project_id}/environments",
            get(environments::list),
        )
        .route(
            "/projects/{project_id}/environments/{name}",
            put(environments::put).delete(environments::delete),
        )
        .route(
            "/projects/{project_id}/environments/{name}/history",
            get(environments::history),
        )
        .route(
            "/projects/{project_id}/environments/{name}/history/{revision}",
            get(environments::revision),
        )
        .route(
            "/projects/{project_id}/environments/{name}/rollback",
            post(environments::rollback),
        )
        .route(
            "/projects/{project_id}/environment-changes",
            get(environments::list_changes),
        )
        .route(
            "/projects/{project_id}/sync-links",
            get(sync_links::list).post(sync_links::create),
        )
        .route(
            "/projects/{project_id}/sync-links/{link_id}",
            delete(sync_links::delete),
        )
        .route(
            "/projects/{project_id}/sync-links/{link_id}/plan",
            post(sync_links::plan),
        )
        .route(
            "/projects/{project_id}/sync-links/{link_id}/run",
            post(sync_links::run),
        )
        .route(
            "/projects/{project_id}/variables",
            get(environments::list_variables),
        )
        .route(
            "/projects/{project_id}/variables/{name}",
            put(environments::set_variable).delete(environments::delete_variable),
        )
        .route(
            "/repositories/{repository_id}/environments",
            get(environments::list),
        )
        .route(
            "/repositories/{repository_id}/environments/{name}",
            put(environments::put).delete(environments::delete),
        )
        .route(
            "/repositories/{repository_id}/environments/{name}/history",
            get(environments::history),
        )
        .route(
            "/repositories/{repository_id}/environments/{name}/history/{revision}",
            get(environments::revision),
        )
        .route(
            "/repositories/{repository_id}/environments/{name}/rollback",
            post(environments::rollback),
        )
        .route(
            "/repositories/{repository_id}/environment-changes",
            get(environments::list_changes),
        )
        .route(
            "/repositories/{repository_id}/sync-links",
            get(sync_links::list).post(sync_links::create),
        )
        .route(
            "/repositories/{repository_id}/sync-links/{link_id}",
            delete(sync_links::delete),
        )
        .route(
            "/repositories/{repository_id}/sync-links/{link_id}/plan",
            post(sync_links::plan),
        )
        .route(
            "/repositories/{repository_id}/sync-links/{link_id}/run",
            post(sync_links::run),
        )
        .route(
            "/repositories/{repository_id}/variables",
            get(environments::list_variables),
        )
        .route(
            "/repositories/{repository_id}/variables/{name}",
            put(environments::set_variable).delete(environments::delete_variable),
        )
        .route("/tasks/{task_id}/release", post(tasks::release::handler))
        .route("/tasks/{task_id}/reports", post(tasks::reports::handler))
        .route("/tasks/{task_id}/requeue", post(tasks::requeue::handler))
        .route("/tasks/{task_id}/split", post(tasks::split::handler))
        .route(
            "/tasks/{task_id}/split-proposals",
            get(tasks::split::proposals),
        )
        .route(
            "/tasks/{task_id}/split-proposals/{proposal_id}/answer",
            post(tasks::split::answer_proposal),
        )
        .route(
            "/tasks/{task_id}/needs-split",
            post(tasks::split::needs_split),
        )
        .route("/limits", get(limits::effective))
        .route(
            "/tasks/{task_id}/flow",
            get(tasks::flow::get).post(tasks::flow::start),
        )
        .route("/tasks/{task_id}/flow/approve", post(tasks::flow::approve))
        .route(
            "/tasks/{task_id}/proposals",
            get(tasks::proposals::list).post(tasks::proposals::propose),
        )
        .route(
            "/tasks/{task_id}/proposals/{proposal_id}/accept",
            post(tasks::proposals::accept),
        )
        .route(
            "/tasks/{task_id}/dependencies/{depends_on_task_id}",
            put(tasks::dependencies::add).delete(tasks::dependencies::remove),
        )
        .route("/dependencies", get(tasks::dependencies::list))
        .route("/reports/interventions", get(operations::interventions))
        .route("/dead-letters", get(operations::dead_letters))
        .route("/dead-letters/{delivery_id}/retry", post(operations::retry))
        .route("/tasks/{task_id}/changes", post(changes::propose::handler))
        .route(
            "/changes/{change_id}/verification",
            get(changes::verification::get),
        )
        .route(
            "/tasks/{task_id}/verification",
            post(changes::verification::handler),
        )
        .route("/changes", get(changes::list::handler))
        .route("/changes/{change_id}", get(changes::get::handler))
        .route(
            "/changes/{change_id}/integration",
            get(changes::integration::handler),
        )
        .route("/changes/{change_id}/diff", get(changes::diff::handler))
        .route(
            "/changes/{change_id}/approve",
            post(changes::review::approve),
        )
        .route("/changes/{change_id}/reject", post(changes::review::reject))
        .route("/events", get(events::list))
        .route("/logs", get(logs::list))
        .route("/logs/stream", get(logs::stream))
        .route("/logs/{entry_id}", get(logs::get))
        .route("/logs/{resource}/{id}", get(logs::resource))
        .route(
            "/projects/{project_id}/agents",
            post(agents::create).get(agents::list),
        )
        .route("/agents/{agent_id}", patch(agents::update))
        .route("/agents/me/signals", get(signals::stream))
        .route("/agents/{agent_id}/commands", post(signals::command))
        .route("/agent-drains", get(signals::drains))
        .route("/attempts", get(attempts::list))
        .route("/attempts/stream", get(attempts::stream))
        .route(
            "/tasks/{task_id}/messages",
            get(attempts::messages).post(attempts::send_message),
        )
        .route("/tasks/{task_id}/control", post(attempts::control))
        .route("/tasks/{task_id}/output", get(attempts::output))
        .route(
            "/tasks/{task_id}/output/stream",
            get(attempts::output_stream),
        )
        .route("/runner-hosts", get(runner_hosts::list))
        .route(
            "/runner-hosts/{host_id}",
            get(runner_hosts::get).put(runner_hosts::register),
        )
        .route(
            "/runner-hosts/{host_id}/availability",
            put(runner_hosts::report_availability),
        )
        .route("/runner-hosts/{host_id}/trust", put(runner_hosts::trust))
        .route("/agents/{agent_id}/disable", post(agents::disable))
        .route("/roles", get(roles::list).post(roles::create))
        .route(
            "/roles/{role_id}",
            get(roles::get).patch(roles::update).delete(roles::delete),
        )
        .route(
            "/role-bindings",
            get(roles::list_bindings).post(roles::create_binding),
        )
        .route("/role-bindings/{binding_id}", delete(roles::delete_binding))
        .route_layer(from_fn_with_state(state, authenticate))
}
