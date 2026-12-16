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
pub(crate) const PER_RESOURCE: [&str; 8] = [
    capability::ATTEMPT_WATCH,
    capability::ATTEMPT_STEER,
    capability::AGENT_STOP,
    capability::AGENT_READ_ANY,
    capability::AGENT_STOP_ANY,
    capability::ATTEMPT_WATCH_ANY,
    capability::ATTEMPT_STEER_ANY,
    capability::ROLE_MANAGE,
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
}

fn everywhere(permission: &'static str) -> Option<Rule> {
    Some(Rule::Everywhere(permission))
}

fn per_resource(permission: &'static str) -> Option<Rule> {
    Some(Rule::PerResource(permission))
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

        // Reading.
        ("GET", "/tasks" | "/tasks/{task_id}") => everywhere(TASK_READ),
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
            "/organizations"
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
        ("POST", "/tasks/{task_id}/messages") => per_resource(ATTEMPT_STEER),
        ("POST", "/agents/{agent_id}/commands") => per_resource(AGENT_STOP),

        // Tasks.
        ("POST", "/tasks" | "/tasks/{task_id}/proposals/{proposal_id}/accept")
        | ("PATCH", "/tasks/{task_id}")
        | ("PUT" | "DELETE", "/tasks/{task_id}/dependencies/{depends_on_task_id}")
        | (
            "GET" | "POST",
            "/connections/{connection_id}/issues" | "/connections/{connection_id}/issue",
        ) => everywhere(TASK_CREATE),
        ("DELETE", "/tasks/{task_id}") => everywhere(TASK_DELETE),
        ("POST", "/tasks/{task_id}/requeue") => everywhere(TASK_REQUEUE),
        ("POST", "/tasks/{task_id}/release") => everywhere(TASK_RELEASE_ANY),
        ("PUT" | "DELETE", "/tags/{resource}/{id}/{key}") => everywhere(TAG_WRITE),

        // Changes.
        ("POST", "/changes/{change_id}/approve" | "/changes/{change_id}/reject") => {
            everywhere(CHANGE_REVIEW)
        }

        // Agents and the machines they run on.
        ("POST", "/projects/{project_id}/agents" | "/agents/{agent_id}/disable")
        | ("PATCH", "/agents/{agent_id}")
        | ("GET", "/runner-hosts" | "/runner-hosts/{host_id}") => everywhere(AGENT_MANAGE),

        // The catalog.
        ("POST", "/organizations" | "/groups" | "/projects" | "/repositories")
        | (
            "PATCH" | "DELETE",
            "/organizations/{organization_id}"
            | "/groups/{group_id}"
            | "/projects/{project_id}"
            | "/repositories/{repository_id}"
            | "/connections/{connection_id}",
        )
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
        )
        | (
            "PUT",
            "/projects/{project_id}/placement-policy" | "/repositories/{repository_id}/connection",
        ) => everywhere(CATALOG_MANAGE),

        // Skills and guardrails stay with the deployment.
        (
            "GET" | "POST",
            "/organizations/{organization_id}/skills"
            | "/organizations/{organization_id}/skills/import",
        )
        | ("GET" | "PUT" | "DELETE", "/skills/{skill_id}")
        | ("GET", "/skills/{skill_id}/scan")
        | ("POST", "/skills/{skill_id}/approve")
        | ("GET" | "POST", "/skills/{skill_id}/assignments")
        | ("DELETE", "/skills/{skill_id}/assignments/{scope}/{scope_id}")
        | ("GET" | "PUT", "/guardrails/{scope}/{id}")
        | ("POST", "/guardrails/validate" | "/guardrails/simulate") => everywhere(CATALOG_MANAGE),

        // How many tests and reviews a change needs.
        ("GET" | "PUT", "/verification/{scope}/{id}")
        | ("GET", "/verification/{scope}/{id}/effective") => everywhere(CATALOG_MANAGE),

        // Roles: defining them is the deployment's; giving and taking them
        // back is checked on the binding's scope.
        ("POST", "/roles") | ("PATCH" | "DELETE", "/roles/{role_id}") => everywhere(ROLE_MANAGE),
        ("POST", "/role-bindings") | ("DELETE", "/role-bindings/{binding_id}") => {
            per_resource(ROLE_MANAGE)
        }

        // Secrets.
        (
            "GET",
            "/organizations/{organization_id}/secrets"
            | "/users/{user_id}/secrets"
            | "/projects/{project_id}/secrets",
        )
        | (
            "PUT" | "DELETE",
            "/organizations/{organization_id}/secrets/{name}"
            | "/users/{user_id}/secrets/{name}"
            | "/projects/{project_id}/secrets/{name}",
        ) => everywhere(SECRET_MANAGE),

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
                | ("GET", "/tasks/{task_id}/skills")
                | ("GET", "/agents/me/signals")
                | ("PUT", "/runner-hosts/{host_id}")
                | ("PUT", "/runner-hosts/{host_id}/availability")
        )
    }

    #[test]
    fn every_route_names_its_permission_or_belongs_to_agents() {
        let routes = registered_routes();
        assert!(routes.len() > 80, "found only {} routes", routes.len());
        for (method, route) in routes {
            assert!(
                rule(&method, &route).is_some() != agent_only(&method, &route),
                "{method} {route}: give it a rule, or list it as agent-only"
            );
        }
    }

    #[test]
    fn handlers_check_per_resource_only_the_permissions_listed() {
        for (method, route) in registered_routes() {
            if let Some(Rule::PerResource(permission) | Rule::Listed(permission)) =
                rule(&method, &route)
            {
                assert!(PER_RESOURCE.contains(&permission), "{method} {route}");
            }
        }
    }
}
