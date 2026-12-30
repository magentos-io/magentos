//! The permission each route needs (`docs/AUTHORIZATION.md`).
//!
//! The middleware in [`crate::auth`] applies [`rule`] to every person who
//! does not administer the deployment; the operator and administrators may
//! call every route, and agents only those of [`crate::auth::agent_may_call`].
//! A route missing here is refused to people: the table fails closed.

use axum::http::Method;
use magentos_contracts::capability;

/// The permissions handlers check on the resource itself, so that a role held
/// on one project is enough to reach their routes.
/// The `*_any` permissions are checked on other people's agents, which are
/// resources too.
pub(crate) const PER_RESOURCE: [&str; 18] = [
    capability::ATTEMPT_WATCH,
    capability::ATTEMPT_STEER,
    capability::AGENT_STOP,
    capability::AGENT_READ_ANY,
    capability::AGENT_STOP_ANY,
    capability::ATTEMPT_WATCH_ANY,
    capability::ATTEMPT_STEER_ANY,
    capability::ROLE_MANAGE,
    capability::TASK_CREATE,
    capability::TASK_DELETE,
    capability::TASK_REQUEUE,
    capability::TASK_RELEASE_ANY,
    capability::TAG_WRITE,
    capability::CHANGE_REVIEW,
    capability::AGENT_MANAGE,
    capability::CATALOG_MANAGE,
    capability::SECRET_MANAGE,
    capability::ENVIRONMENT_MANAGE,
];

/// What a route needs of its caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rule {
    /// Any authenticated caller.
    Anyone,
    /// The permission on every resource: a role held on the deployment.
    Everywhere(&'static str),
    /// The permission on the resource the route names, which the handler
    /// checks; the middleware lets through whoever holds it anywhere.
    PerResource(&'static str),
    /// A list, which the handler filters to where the permission reaches.
    Listed(&'static str),
    /// The permission on the resource the route's path names, which the
    /// middleware looks up before the handler runs.
    On(&'static str, Target),
}

/// The resource a path names, for [`Rule::On`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    /// `{task_id}`.
    Task,
    /// `{change_id}`.
    Change,
    /// `{change_id}` of an environment change: where its environment's scope sits.
    EnvironmentChange,
    /// `{repository_id}`.
    Repository,
    /// `{project_id}`.
    Project,
    /// `{organization_id}`.
    Organization,
    /// `{agent_id}`.
    Agent,
    /// `{resource}` and `{id}` of the tag routes: a task, repository,
    /// project, or agent.
    Tagged,
}

fn everywhere(permission: &'static str) -> Option<Rule> {
    Some(Rule::Everywhere(permission))
}

fn per_resource(permission: &'static str) -> Option<Rule> {
    Some(Rule::PerResource(permission))
}

fn on(permission: &'static str, target: Target) -> Option<Rule> {
    Some(Rule::On(permission, target))
}

fn listed(permission: &'static str) -> Option<Rule> {
    Some(Rule::Listed(permission))
}

/// What `method` on the route template `route` needs, or `None` when the
/// route is not one people may call.
pub(crate) fn rule(method: &Method, route: &str) -> Option<Rule> {
    use capability::*;

    let route = route.strip_prefix("/v1").unwrap_or(route);
    match (method.as_str(), route) {
        ("GET", "/me") => Some(Rule::Anyone),
        // A person reads and writes their own preferences; the handler refuses
        // anyone who is not a signed-in person.
        ("GET" | "PUT", "/me/preferences") => Some(Rule::Anyone),
        // Anyone asks about themselves; the handler keeps asking about
        // someone else to administrators.
        ("POST", "/access/can") => Some(Rule::Anyone),

        // Reading.
        (
            "GET",
            "/tasks"
            | "/tasks/{task_id}"
            | "/tasks/{task_id}/flow"
            | "/tasks/{task_id}/split-proposals",
        ) => everywhere(TASK_READ),
        (
            "GET",
            "/changes"
            | "/changes/{change_id}"
            | "/changes/{change_id}/integration"
            | "/changes/{change_id}/verification"
            | "/changes/{change_id}/diff",
        ) => everywhere(CHANGE_READ),
        (
            "GET",
            "/repositories/{repository_id}/head"
            | "/repositories/{repository_id}/tree"
            | "/repositories/{repository_id}/file",
        ) => everywhere(CODE_READ),
        (
            "GET",
            "/tenants"
            | "/tenants/{tenant_id}"
            | "/organizations"
            | "/organizations/{organization_id}"
            | "/users"
            | "/users/{user_id}"
            | "/groups"
            | "/groups/{group_id}"
            | "/groups/{group_id}/members"
            | "/projects"
            | "/projects/{project_id}"
            | "/projects/{project_id}/agents"
            | "/projects/{project_id}/placement-policy"
            | "/repositories"
            | "/repositories/{repository_id}"
            | "/tree/{resource}/{id}"
            | "/tags/{resource}/{id}"
            | "/dependencies"
            | "/roles"
            | "/roles/{role_id}"
            | "/role-bindings",
        )
        | ("POST", "/projects/{project_id}/placement/simulate") => everywhere(CATALOG_READ),

        // Watching and steering agents at work.
        ("GET", "/attempts" | "/attempts/stream" | "/agent-drains") => listed(ATTEMPT_WATCH),
        (
            "GET",
            "/tasks/{task_id}/messages"
            | "/tasks/{task_id}/proposals"
            | "/tasks/{task_id}/output"
            | "/tasks/{task_id}/output/stream",
        ) => per_resource(ATTEMPT_WATCH),
        ("POST", "/tasks/{task_id}/messages" | "/tasks/{task_id}/control") => {
            per_resource(ATTEMPT_STEER)
        }
        ("POST", "/agents/{agent_id}/commands") => per_resource(AGENT_STOP),

        // Tasks.
        // A new task names its repository in the body: the handler checks it.
        ("POST", "/tasks" | "/features/materialize") => per_resource(TASK_CREATE),
        ("POST", "/tasks/{task_id}/proposals/{proposal_id}/accept")
        | ("PATCH", "/tasks/{task_id}")
        | ("POST", "/tasks/{task_id}/split")
        | ("POST", "/tasks/{task_id}/split-proposals/{proposal_id}/answer")
        | ("POST", "/tasks/{task_id}/flow")
        | ("POST", "/tasks/{task_id}/flow/approve")
        | ("PUT" | "DELETE", "/tasks/{task_id}/dependencies/{depends_on_task_id}") => {
            on(TASK_CREATE, Target::Task)
        }
        (
            "GET" | "POST",
            "/connections/{connection_id}/issues" | "/connections/{connection_id}/issue",
        ) => everywhere(TASK_CREATE),
        ("DELETE", "/tasks/{task_id}") => on(TASK_DELETE, Target::Task),
        ("POST", "/tasks/{task_id}/requeue") => on(TASK_REQUEUE, Target::Task),
        ("POST", "/tasks/{task_id}/release") => on(TASK_RELEASE_ANY, Target::Task),
        ("PUT" | "DELETE", "/tags/{resource}/{id}/{key}") => on(TAG_WRITE, Target::Tagged),

        // Changes.
        ("POST", "/changes/{change_id}/approve" | "/changes/{change_id}/reject") => {
            on(CHANGE_REVIEW, Target::Change)
        }

        // Agents and the machines they run on.
        ("POST", "/projects/{project_id}/agents") => on(AGENT_MANAGE, Target::Project),
        ("POST", "/agents/{agent_id}/disable") | ("PATCH", "/agents/{agent_id}") => {
            on(AGENT_MANAGE, Target::Agent)
        }
        ("GET", "/runner-hosts" | "/runner-hosts/{host_id}") => everywhere(AGENT_MANAGE),
        ("PUT", "/runner-hosts/{host_id}/trust") => everywhere(AGENT_MANAGE),

        // The catalog. Creating the first things in a place, and moving them
        // between places, stay with the deployment; changing what sits in a
        // place is checked on that place.
        ("POST", "/projects") => per_resource(CATALOG_MANAGE),
        // The API fetches a repository's remote itself, so naming one chooses
        // where the server connects: it stays with the deployment.
        ("POST", "/repositories") => everywhere(CATALOG_MANAGE),
        ("PATCH" | "DELETE", "/organizations/{organization_id}") => {
            on(CATALOG_MANAGE, Target::Organization)
        }
        ("PATCH" | "DELETE", "/projects/{project_id}")
        | ("PUT", "/projects/{project_id}/placement-policy") => on(CATALOG_MANAGE, Target::Project),
        ("PATCH" | "DELETE", "/repositories/{repository_id}") => {
            on(CATALOG_MANAGE, Target::Repository)
        }
        // A connection holds credentials and is not scoped to a project yet:
        // naming one stays with the deployment.
        ("PUT", "/repositories/{repository_id}/connection") => everywhere(CATALOG_MANAGE),
        ("POST", "/tenants" | "/organizations" | "/groups")
        | ("PATCH" | "DELETE", "/groups/{group_id}" | "/connections/{connection_id}")
        | ("DELETE", "/users/{user_id}")
        | ("PUT" | "DELETE", "/groups/{group_id}/members/{user_id}")
        | (
            "POST",
            "/groups/{group_id}/move"
            | "/projects/{project_id}/move"
            | "/repositories/{repository_id}/move",
        )
        | (
            "GET",
            "/projects/{project_id}/move"
            | "/repositories/{repository_id}/move"
            | "/connections"
            | "/connections/{connection_id}"
            | "/connections/{connection_id}/discover",
        )
        | (
            "POST",
            "/connections"
            | "/connections/oauth/authorize"
            | "/connections/oauth/complete"
            | "/connections/oauth/device"
            | "/connections/oauth/device/poll",
        ) => everywhere(CATALOG_MANAGE),

        // Skills of an organization belong to it; what a skill is assigned to
        // and the guardrails and verification settings stay with the deployment.
        ("GET" | "POST", "/organizations/{organization_id}/skills")
        | ("GET" | "POST", "/organizations/{organization_id}/instructions") => {
            on(CATALOG_MANAGE, Target::Organization)
        }
        // Importing reads through a connection, which holds credentials and
        // is not scoped to an organization: it stays with the deployment.
        ("POST", "/organizations/{organization_id}/skills/import") => everywhere(CATALOG_MANAGE),
        ("GET" | "PUT" | "DELETE", "/skills/{skill_id}")
        | ("GET", "/skills/{skill_id}/scan")
        | ("POST", "/skills/{skill_id}/approve")
        | ("GET" | "POST", "/skills/{skill_id}/assignments")
        | ("DELETE", "/skills/{skill_id}/assignments/{scope}/{scope_id}")
        | ("GET" | "PUT" | "DELETE", "/instructions/{instruction_id}")
        | ("GET", "/instructions/{instruction_id}/scan" | "/instructions/effective")
        | ("POST", "/instructions/{instruction_id}/approve")
        | ("GET" | "POST", "/instructions/{instruction_id}/assignments")
        | ("DELETE", "/instructions/{instruction_id}/assignments/{scope}/{scope_id}")
        | ("GET" | "PUT", "/guardrails/{scope}/{id}")
        | ("GET" | "PUT", "/verification/{scope}/{id}")
        | ("GET", "/verification/{scope}/{id}/effective")
        | ("POST", "/guardrails/validate" | "/guardrails/simulate") => everywhere(CATALOG_MANAGE),

        // Roles: defining them is the deployment's; giving and taking them
        // back is checked on the binding's scope.
        ("POST", "/roles") | ("PATCH" | "DELETE", "/roles/{role_id}") => everywhere(ROLE_MANAGE),
        ("POST", "/role-bindings") | ("DELETE", "/role-bindings/{binding_id}") => {
            per_resource(ROLE_MANAGE)
        }

        // Secrets.
        ("GET", "/organizations/{organization_id}/secrets")
        | ("PUT" | "DELETE", "/organizations/{organization_id}/secrets/{name}") => {
            on(SECRET_MANAGE, Target::Organization)
        }
        ("GET", "/projects/{project_id}/secrets")
        | ("PUT" | "DELETE", "/projects/{project_id}/secrets/{name}") => {
            on(SECRET_MANAGE, Target::Project)
        }
        ("GET", "/repositories/{repository_id}/secrets")
        | ("PUT" | "DELETE", "/repositories/{repository_id}/secrets/{name}") => {
            on(SECRET_MANAGE, Target::Repository)
        }
        ("GET", "/users/{user_id}/secrets")
        | ("PUT" | "DELETE", "/users/{user_id}/secrets/{name}") => everywhere(SECRET_MANAGE),
        (
            "GET",
            "/organizations/{organization_id}/environments"
            | "/organizations/{organization_id}/variables",
        )
        | (
            "PUT" | "DELETE",
            "/organizations/{organization_id}/environments/{name}"
            | "/organizations/{organization_id}/variables/{name}",
        ) => on(ENVIRONMENT_MANAGE, Target::Organization),
        ("GET", "/projects/{project_id}/environments" | "/projects/{project_id}/variables")
        | (
            "PUT" | "DELETE",
            "/projects/{project_id}/environments/{name}"
            | "/projects/{project_id}/variables/{name}",
        ) => on(ENVIRONMENT_MANAGE, Target::Project),
        (
            "GET",
            "/repositories/{repository_id}/environments"
            | "/repositories/{repository_id}/variables",
        )
        | (
            "PUT" | "DELETE",
            "/repositories/{repository_id}/environments/{name}"
            | "/repositories/{repository_id}/variables/{name}",
        ) => on(ENVIRONMENT_MANAGE, Target::Repository),
        ("GET", "/users/{user_id}/environments" | "/users/{user_id}/variables")
        | (
            "PUT" | "DELETE",
            "/users/{user_id}/environments/{name}" | "/users/{user_id}/variables/{name}",
        ) => everywhere(ENVIRONMENT_MANAGE),

        (
            "GET",
            "/organizations/{organization_id}/environments/{name}/history"
            | "/organizations/{organization_id}/environments/{name}/history/{revision}",
        )
        | ("POST", "/organizations/{organization_id}/environments/{name}/rollback") => {
            on(ENVIRONMENT_MANAGE, Target::Organization)
        }
        (
            "GET",
            "/projects/{project_id}/environments/{name}/history"
            | "/projects/{project_id}/environments/{name}/history/{revision}",
        )
        | ("POST", "/projects/{project_id}/environments/{name}/rollback") => {
            on(ENVIRONMENT_MANAGE, Target::Project)
        }
        (
            "GET",
            "/repositories/{repository_id}/environments/{name}/history"
            | "/repositories/{repository_id}/environments/{name}/history/{revision}",
        )
        | ("POST", "/repositories/{repository_id}/environments/{name}/rollback") => {
            on(ENVIRONMENT_MANAGE, Target::Repository)
        }
        (
            "GET",
            "/users/{user_id}/environments/{name}/history"
            | "/users/{user_id}/environments/{name}/history/{revision}",
        )
        | ("POST", "/users/{user_id}/environments/{name}/rollback") => {
            everywhere(ENVIRONMENT_MANAGE)
        }

        (
            "POST",
            "/environment-changes/{change_id}/approve" | "/environment-changes/{change_id}/reject",
        ) => on(ENVIRONMENT_MANAGE, Target::EnvironmentChange),
        ("GET", "/organizations/{organization_id}/environment-changes") => {
            on(ENVIRONMENT_MANAGE, Target::Organization)
        }
        ("GET", "/projects/{project_id}/environment-changes") => {
            on(ENVIRONMENT_MANAGE, Target::Project)
        }
        ("GET", "/repositories/{repository_id}/environment-changes") => {
            on(ENVIRONMENT_MANAGE, Target::Repository)
        }
        ("GET", "/users/{user_id}/environment-changes") => everywhere(ENVIRONMENT_MANAGE),

        ("GET" | "POST", "/organizations/{organization_id}/sync-links")
        | (
            "DELETE" | "POST",
            "/organizations/{organization_id}/sync-links/{link_id}"
            | "/organizations/{organization_id}/sync-links/{link_id}/plan"
            | "/organizations/{organization_id}/sync-links/{link_id}/run",
        ) => on(ENVIRONMENT_MANAGE, Target::Organization),
        ("GET" | "POST", "/projects/{project_id}/sync-links")
        | (
            "DELETE" | "POST",
            "/projects/{project_id}/sync-links/{link_id}"
            | "/projects/{project_id}/sync-links/{link_id}/plan"
            | "/projects/{project_id}/sync-links/{link_id}/run",
        ) => on(ENVIRONMENT_MANAGE, Target::Project),
        ("GET" | "POST", "/repositories/{repository_id}/sync-links")
        | (
            "DELETE" | "POST",
            "/repositories/{repository_id}/sync-links/{link_id}"
            | "/repositories/{repository_id}/sync-links/{link_id}/plan"
            | "/repositories/{repository_id}/sync-links/{link_id}/run",
        ) => on(ENVIRONMENT_MANAGE, Target::Repository),
        ("GET" | "POST", "/users/{user_id}/sync-links")
        | (
            "DELETE" | "POST",
            "/users/{user_id}/sync-links/{link_id}"
            | "/users/{user_id}/sync-links/{link_id}/plan"
            | "/users/{user_id}/sync-links/{link_id}/run",
        ) => everywhere(ENVIRONMENT_MANAGE),

        // The deployment.
        (
            "GET",
            "/logs"
            | "/logs/stream"
            | "/logs/{entry_id}"
            | "/logs/{resource}/{id}"
            | "/reports/interventions",
        ) => everywhere(LOG_READ),
        ("GET", "/events") => everywhere(EVENTS_EXPORT),
        ("GET", "/dead-letters") | ("POST", "/dead-letters/{delivery_id}/retry") => {
            everywhere(DELIVERY_MANAGE)
        }

        // What only agents do: leases, reports, proposals, and their hosts.
        // Kits and access: reading is the catalog's; changing who may do what,
        // or what runs, stays with whoever manages the deployment's catalog.
        (
            "GET",
            "/access/capabilities"
            | "/access/requests"
            | "/access/requests/{request_id}"
            | "/access/delegation"
            | "/kits/catalog"
            | "/kits/layers"
            | "/kits/images"
            | "/kits/images/{image_id}",
        ) => everywhere(CATALOG_READ),
        (
            "GET",
            "/limits"
            | "/blueprints"
            | "/loops/preview"
            | "/documents/{kind}"
            | "/documents/{kind}/proposals"
            | "/documents/{kind}/{name}"
            | "/documents/{kind}/{name}/layers"
            | "/documents/{kind}/{name}/revisions"
            | "/documents/{kind}/{name}/revisions/{revision}"
            | "/documents/{kind}/{name}/diff",
        ) => everywhere(CATALOG_READ),
        (
            "PUT" | "POST",
            "/features/{name}/answer"
            | "/documents/{kind}/{name}"
            | "/documents/{kind}/{name}/rollback"
            | "/documents/{kind}/{name}/status"
            | "/documents/{kind}/{name}/proposals"
            | "/documents/proposals/{proposal_id}/answer",
        ) => everywhere(DOCUMENT_MANAGE),
        (
            "GET" | "POST" | "PUT" | "DELETE",
            "/access/grants"
            | "/access/grants/{grant_id}"
            | "/access/requests/{request_id}/answer"
            | "/access/delegation"
            | "/kits/reload"
            | "/kits/settings"
            | "/kits/images",
        ) => everywhere(CATALOG_MANAGE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::{PER_RESOURCE, Rule, rule};

    /// Each `(method, route)` that `routes/v1/mod.rs` registers.
    fn registered_routes() -> Vec<(Method, String)> {
        let source = include_str!("routes/v1/mod.rs");
        let mut routes = Vec::new();
        for registration in source.split(".route(").skip(1) {
            let mut parts = registration.splitn(3, '"');
            let (Some(_), Some(path), Some(handlers)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            for (method, name) in [
                (Method::GET, "get("),
                (Method::POST, "post("),
                (Method::PUT, "put("),
                (Method::PATCH, "patch("),
                (Method::DELETE, "delete("),
            ] {
                let called = handlers.match_indices(name).any(|(index, _)| {
                    !handlers[..index]
                        .ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == ':')
                });
                if called {
                    routes.push((method, format!("/v1{path}")));
                }
            }
        }
        routes
    }

    /// What agents alone call: they are the only principals that hold leases,
    /// report, and propose.
    fn agent_only(method: &Method, route: &str) -> bool {
        matches!(
            (method.as_str(), route.strip_prefix("/v1").unwrap_or(route)),
            ("POST", "/tasks/next")
                | ("POST", "/tasks/{task_id}/claim")
                | ("POST", "/tasks/{task_id}/renew")
                | ("POST", "/tasks/{task_id}/reports")
                | ("POST", "/tasks/{task_id}/changes")
                | ("POST", "/tasks/{task_id}/proposals")
                | ("POST", "/tasks/{task_id}/verification")
                | ("GET", "/tasks/{task_id}/secrets")
                | ("GET", "/tasks/{task_id}/environment")
                | ("GET", "/tasks/{task_id}/parcel")
                | ("POST", "/tasks/{task_id}/environment/changes")
                | ("GET", "/tasks/{task_id}/skills")
                | ("GET", "/tasks/{task_id}/instructions")
                | ("POST", "/tasks/{task_id}/needs-split")
                | ("GET", "/agents/me/signals")
                | ("POST", "/access/requests")
                | ("POST", "/kits/profile")
                | ("POST", "/kits/images/claim")
                | ("POST", "/kits/images/{image_id}/report")
                | ("PUT", "/runner-hosts/{host_id}")
                | ("PUT", "/runner-hosts/{host_id}/availability")
        )
    }

    #[test]
    fn every_route_names_its_permission_or_belongs_to_agents() {
        let routes = registered_routes();
        assert!(routes.len() > 80, "found only {} routes", routes.len());
        let unsettled: Vec<String> = routes
            .into_iter()
            .filter(|(method, route)| rule(method, route).is_some() == agent_only(method, route))
            .map(|(method, route)| format!("{method} {route}"))
            .collect();
        assert!(
            unsettled.is_empty(),
            "give each a rule, or list it as agent-only: {unsettled:#?}"
        );
    }

    #[test]
    fn handlers_check_per_resource_only_the_permissions_listed() {
        for (method, route) in registered_routes() {
            if let Some(
                Rule::PerResource(permission) | Rule::Listed(permission) | Rule::On(permission, _),
            ) = rule(&method, &route)
            {
                assert!(PER_RESOURCE.contains(&permission), "{method} {route}");
            }
        }
    }
}
