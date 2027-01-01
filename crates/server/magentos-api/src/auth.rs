//! Bearer-token authentication, the route policy, and change attribution.
//!
//! Every `/v1` request carries `Authorization: Bearer <token>`: an access
//! token of the identity service, verified here against its published keys,
//! or a credential (an agent key, the operator token) that the identity
//! service exchanges for one (see [`Authenticator`]). The API never stores or
//! checks a credential itself. An agent may only call the routes in
//! [`agent_may_call`], and only on its own project, which storage enforces.
//! A person may call a route when their [`Grants`] hold the permission that
//! [`policy::rule`] names for it (`docs/AUTHORIZATION.md`).
//!
//! Who acts comes from the token alone: no header names a user.

use axum::{
    extract::{FromRequestParts, MatchedPath, Request, State},
    http::{HeaderMap, Method, header::AUTHORIZATION, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use magentos_auth_token::{AccessClaims, AuthenticateError, InstanceRole, MCP_SCOPE, TokenKind};
use magentos_contracts::{
    AgentId, AgentPrincipal, ChangeId, OrganizationId, Principal, ProjectId, RepositoryId, TaskId,
    UserId, UserPrincipal,
};
use magentos_domain::authorization::{Grants, Location};
use magentos_storage::{ChangeContext, with_change_context};
use uuid::Uuid;

use crate::{
    error::ApiError,
    policy::{self, Rule, Target},
    state::AppState,
};

pub use magentos_auth_token::Authenticator;

const REQUEST_ID_HEADER: &str = "x-request-id";
const MAX_REQUEST_ID_LENGTH: usize = 128;

/// The principal a verified access token stands for.
pub(crate) fn principal(claims: &AccessClaims) -> Result<Principal, ApiError> {
    match claims.kind {
        TokenKind::Operator => Ok(Principal::Operator),
        TokenKind::Agent => match (claims.subject_id(), claims.project) {
            (Some(agent_id), Some(project_id)) => Ok(Principal::Agent(AgentPrincipal {
                agent_id: AgentId(agent_id),
                project_id,
            })),
            _ => Err(ApiError::Unauthenticated(
                "the agent access token names no agent or project".into(),
            )),
        },
        TokenKind::User => claims
            .subject_id()
            .map(|user_id| {
                Principal::User(UserPrincipal {
                    user_id: UserId(user_id),
                    admin: claims.instance_role == Some(InstanceRole::Admin),
                })
            })
            .ok_or_else(|| ApiError::Unauthenticated("the user access token names no user".into())),
        TokenKind::Service => Err(ApiError::Forbidden(
            "a service key reaches only the services its scopes name, not the control plane".into(),
        )),
    }
}

/// Maps a refused bearer to 401, and an unreachable identity service to 503.
pub(crate) fn authentication_error(error: AuthenticateError) -> ApiError {
    match error {
        AuthenticateError::Invalid(reason) => ApiError::Unauthenticated(reason),
        AuthenticateError::Unavailable(reason) => {
            tracing::warn!(%reason, "the identity service is unavailable");
            ApiError::IdentityUnavailable
        }
    }
}

/// Routes an agent token may call, by method and route template. Everything
/// else is operator-only.
pub(crate) fn agent_may_call(method: &Method, route: &str) -> bool {
    let route = route.strip_prefix("/v1").unwrap_or(route);
    matches!(
        (method.as_str(), route),
        ("GET", "/me")
            | ("GET", "/tasks")
            | ("GET", "/tasks/{task_id}")
            | ("POST", "/tasks/next")
            | ("POST", "/tasks/{task_id}/claim")
            | ("POST", "/tasks/{task_id}/renew")
            | ("POST", "/tasks/{task_id}/release")
            | ("POST", "/tasks/{task_id}/reports")
            | ("GET", "/agents/me/signals")
            | ("GET", "/access/capabilities")
            | ("POST", "/kits/profile")
            | ("POST", "/kits/images/claim")
            | ("POST", "/kits/images/{image_id}/report")
            | ("GET", "/kits/images/{image_id}")
            | ("POST", "/access/can")
            | ("GET", "/access/requests")
            | ("GET", "/access/requests/{request_id}")
            | ("POST", "/access/requests")
            | ("GET", "/tasks/{task_id}/secrets")
            | ("GET", "/tasks/{task_id}/environment")
            | ("GET", "/tasks/{task_id}/parcel")
            | ("POST", "/tasks/{task_id}/environment/changes")
            | ("GET", "/tasks/{task_id}/skills")
            | ("GET", "/tasks/{task_id}/instructions")
            | ("POST", "/tasks/{task_id}/changes")
            | ("POST", "/tasks/{task_id}/proposals")
            | ("POST", "/tasks/{task_id}/split")
            | ("POST", "/tasks/{task_id}/needs-split")
            | ("GET", "/limits")
            | ("POST", "/tasks/{task_id}/verification")
            | ("PUT", "/runner-hosts/{host_id}")
            | ("PUT", "/runner-hosts/{host_id}/availability")
            | ("GET", "/changes")
            | ("GET", "/changes/{change_id}")
            | ("GET", "/changes/{change_id}/integration")
            | ("GET", "/changes/{change_id}/diff")
            | ("GET", "/changes/{change_id}/verification")
    )
}

/// Whether the token of a connected client (scope `io.magentos.mcp`) may call
/// `route`: only what the MCP server's tools call. Such a token is an
/// agent's, and `agent_may_call` applies too; this is the narrower list, so
/// that a token pasted into an MCP client cannot reach secrets, environments,
/// parcels, runner hosts, or anything else an agent's own token reaches.
pub(crate) fn mcp_may_call(method: &Method, route: &str) -> bool {
    let route = route.strip_prefix("/v1").unwrap_or(route);
    matches!(
        (method.as_str(), route),
        ("GET", "/tasks")
            | ("GET", "/tasks/{task_id}")
            | ("POST", "/tasks/next")
            | ("POST", "/tasks/{task_id}/claim")
            | ("POST", "/tasks/{task_id}/renew")
            | ("POST", "/tasks/{task_id}/release")
            | ("POST", "/tasks/{task_id}/changes")
            | ("POST", "/tasks/{task_id}/verification")
            | ("POST", "/access/requests")
            | ("GET", "/changes")
            | ("GET", "/changes/{change_id}")
    )
}

/// Authenticates the request, applies the route policy, and runs the handler
/// inside a change context attributed to the caller.
pub(crate) async fn authenticate(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    match authorize(&state, request).await {
        Ok((context, request)) => with_change_context(context, next.run(request))
            .await
            .into_response(),
        Err(error) => error.into_response(),
    }
}

async fn authorize(
    state: &AppState,
    request: Request,
) -> Result<(ChangeContext, Request), ApiError> {
    let (mut parts, body) = request.into_parts();
    let token = bearer_token(&parts.headers)?;
    let claims = state
        .authenticator
        .authenticate(token)
        .await
        .map_err(authentication_error)?;
    let principal = principal(&claims)?;
    let route = parts
        .extensions
        .get::<MatchedPath>()
        .map_or("", MatchedPath::as_str);
    let grants = match principal {
        Principal::Operator => Grants::operator(),
        // An administrator's own agents are theirs too: administering the
        // deployment does not read other people's.
        Principal::User(user) => {
            Grants::person(user.admin, state.store.held_grants(user.user_id).await?)
        }
        Principal::Agent(_) | Principal::Worker => Grants::default(),
    };
    let allowed = match principal {
        Principal::Agent(_) if claims.has_scope(MCP_SCOPE) => {
            agent_may_call(&parts.method, route) && mcp_may_call(&parts.method, route)
        }
        Principal::Agent(_) => agent_may_call(&parts.method, route),
        Principal::User(user) if !user.admin => match policy::rule(&parts.method, route) {
            None => false,
            Some(Rule::Anyone | Rule::Listed(_)) => true,
            Some(Rule::Everywhere(permission)) => grants.allows_everywhere(permission),
            Some(Rule::PerResource(permission)) => grants.allows_somewhere(permission),
            Some(Rule::On(permission, target)) => {
                // Nothing to look up when no role could allow it anywhere.
                grants.allows_somewhere(permission) && {
                    let params = path_parameters(route, parts.uri.path());
                    let location = locate(state, target, &params).await?;
                    CallerGrants(grants.clone())
                        .require(permission, location)
                        .is_ok()
                }
            }
        },
        Principal::Operator | Principal::User(_) | Principal::Worker => true,
    };
    if !allowed {
        return Err(ApiError::Forbidden(
            "no role you hold allows this operation".into(),
        ));
    }

    // Clients may supply this header, so it is only a correlation label.
    let request_id = parts
        .headers
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= MAX_REQUEST_ID_LENGTH)
        .map(str::to_owned);
    parts.extensions.insert(principal);
    parts.extensions.insert(grants.clone());
    let context = ChangeContext {
        principal: Some(principal),
        request_id,
    };
    Ok((context, Request::from_parts(parts, body)))
}

/// The parameters of `path` that the route `template` names: its `{name}`
/// segments, with what the request holds there.
fn path_parameters<'a>(template: &'a str, path: &'a str) -> Vec<(&'a str, &'a str)> {
    // From the end: the matched template may leave out a prefix the router
    // nests it under, which the path still holds.
    template
        .rsplit('/')
        .zip(path.rsplit('/'))
        .filter_map(|(segment, value)| {
            let name = segment.strip_prefix('{')?.strip_suffix('}')?;
            Some((name, value))
        })
        .collect()
}

/// Where the resource that `parameters` name for `target` sits, or `None`
/// when there is no such resource or the parameter is not an identifier.
async fn locate(
    state: &AppState,
    target: Target,
    parameters: &[(&str, &str)],
) -> Result<Option<Location>, ApiError> {
    let find = |name: &str| -> Option<Uuid> {
        parameters
            .iter()
            .find(|(parameter, _)| *parameter == name)
            .and_then(|(_, value)| value.parse().ok())
    };
    let store = &state.store;
    Ok(match target {
        Target::Task => match find("task_id") {
            Some(id) => store.task_location(TaskId(id)).await?,
            None => None,
        },
        Target::Change => match find("change_id") {
            Some(id) => store.change_location(ChangeId(id)).await?,
            None => None,
        },
        Target::EnvironmentChange => match find("change_id") {
            Some(id) => {
                store
                    .environment_change_location(magentos_contracts::EnvironmentChangeId(id))
                    .await?
            }
            None => None,
        },
        Target::Repository => match find("repository_id") {
            Some(id) => store.repository_location(RepositoryId(id)).await?,
            None => None,
        },
        Target::Project => match find("project_id") {
            Some(id) => store.project_location(ProjectId(id)).await?,
            None => None,
        },
        Target::Organization => match find("organization_id") {
            Some(id) => store.organization_location(OrganizationId(id)).await?,
            None => None,
        },
        Target::Agent => match find("agent_id") {
            Some(id) => store.agent_location(AgentId(id)).await?,
            None => None,
        },
        Target::Tagged => {
            let kind = parameters
                .iter()
                .find(|(parameter, _)| *parameter == "resource")
                .map(|(_, value)| *value);
            let Some(id) = find("id") else {
                return Ok(None);
            };
            match kind {
                Some("task" | "tasks") => store.task_location(TaskId(id)).await?,
                Some("repository" | "repositories") => {
                    store.repository_location(RepositoryId(id)).await?
                }
                Some("project" | "projects") => store.project_location(ProjectId(id)).await?,
                Some("agent" | "agents") => store.agent_location(AgentId(id)).await?,
                _ => None,
            }
        }
    })
}

fn bearer_token(headers: &HeaderMap) -> Result<&str, ApiError> {
    let value = headers.get(AUTHORIZATION).ok_or_else(|| {
        ApiError::Unauthenticated("an Authorization: Bearer token is required".into())
    })?;
    value
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            ApiError::Unauthenticated("the Authorization header must be `Bearer <token>`".into())
        })
}

/// The authenticated caller of a request.
pub(crate) struct Caller(pub(crate) Principal);

impl Caller {
    /// Project an agent is confined to; `None` for the operator.
    pub(crate) fn project_scope(&self) -> Option<magentos_contracts::ProjectId> {
        match self.0 {
            Principal::Agent(agent) => Some(agent.project_id),
            Principal::Operator | Principal::User(_) | Principal::Worker => None,
        }
    }
}

/// The grants of the request's caller: what a person may do and where.
/// Empty for agents, whose routes are fixed.
pub(crate) struct CallerGrants(pub(crate) Grants);

impl<S: Send + Sync> FromRequestParts<S> for CallerGrants {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Grants>()
            .cloned()
            .map(Self)
            .ok_or_else(|| ApiError::Unauthenticated("the request is not authenticated".into()))
    }
}

impl CallerGrants {
    /// Refuses unless the caller may do `permission` on a resource at
    /// `location`. An unknown resource (`None`) is refused unless the caller
    /// may do it everywhere, so a refusal never tells whether it exists.
    pub(crate) fn require(
        &self,
        permission: &str,
        location: Option<Location>,
    ) -> Result<(), ApiError> {
        let allowed = match location {
            Some(location) => self.0.allowing(permission, location).is_some(),
            None => self.0.allows_everywhere(permission),
        };
        if allowed {
            Ok(())
        } else {
            Err(ApiError::Forbidden(format!(
                "no role you hold allows {permission} here"
            )))
        }
    }
}

/// The user acting on a request, recorded on audit events: the user the
/// token was issued to, never one the request names.
pub(crate) struct ActingUser(pub(crate) Option<UserId>);

impl<S: Send + Sync> FromRequestParts<S> for ActingUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Caller(principal) = Caller::from_request_parts(parts, state).await?;
        Ok(Self(principal.acting_user()))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Principal>()
            .copied()
            .map(Self)
            .ok_or_else(|| ApiError::Unauthenticated("the request is not authenticated".into()))
    }
}

/// The authenticated agent of a request that only an agent may make, such as
/// claiming a task: a lease needs a holder, and the operator is not one.
pub(crate) struct AgentCaller(pub(crate) AgentPrincipal);

impl<S: Send + Sync> FromRequestParts<S> for AgentCaller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Caller::from_request_parts(parts, state).await?.0 {
            Principal::Agent(agent) => Ok(Self(agent)),
            Principal::Operator | Principal::User(_) | Principal::Worker => {
                Err(ApiError::Forbidden(
                    "only an agent token can hold a lease or propose a change".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use magentos_auth_token::{AccessClaims, TokenKind};
    use magentos_contracts::{Principal, ProjectId};
    use uuid::Uuid;

    use super::{agent_may_call, mcp_may_call, principal};

    #[test]
    fn a_connected_client_reaches_only_what_the_mcp_tools_call() {
        // The eleven tools of docs/MCP.md.
        for (method, route) in [
            (Method::GET, "/v1/tasks"),
            (Method::GET, "/v1/tasks/{task_id}"),
            (Method::POST, "/v1/tasks/next"),
            (Method::POST, "/v1/tasks/{task_id}/claim"),
            (Method::POST, "/v1/tasks/{task_id}/renew"),
            (Method::POST, "/v1/tasks/{task_id}/release"),
            (Method::POST, "/v1/tasks/{task_id}/changes"),
            (Method::POST, "/v1/tasks/{task_id}/verification"),
            (Method::POST, "/v1/access/requests"),
            (Method::GET, "/v1/changes"),
            (Method::GET, "/v1/changes/{change_id}"),
        ] {
            assert!(mcp_may_call(&method, route), "{method} {route}");
            assert!(
                agent_may_call(&method, route),
                "the list is a subset of an agent's: {method} {route}"
            );
        }
        // Routes an agent's own token reaches, and a connected client's does not.
        for (method, route) in [
            (Method::GET, "/v1/me"),
            (Method::GET, "/v1/tasks/{task_id}/secrets"),
            (Method::GET, "/v1/tasks/{task_id}/environment"),
            (Method::GET, "/v1/tasks/{task_id}/parcel"),
            (Method::POST, "/v1/tasks/{task_id}/environment/changes"),
            (Method::POST, "/v1/tasks/{task_id}/split"),
            (Method::POST, "/v1/tasks/{task_id}/proposals"),
            (Method::PUT, "/v1/runner-hosts/{host_id}"),
            (Method::GET, "/v1/changes/{change_id}/diff"),
            (Method::GET, "/v1/agents/me/signals"),
            (Method::POST, "/v1/tasks/{task_id}/reports"),
        ] {
            assert!(agent_may_call(&method, route), "{method} {route}");
            assert!(!mcp_may_call(&method, route), "{method} {route}");
        }
        assert!(!mcp_may_call(&Method::DELETE, "/v1/tasks/{task_id}"));
    }

    #[test]
    fn agents_reach_only_their_lease_and_change_routes() {
        for (method, route) in [
            (Method::GET, "/v1/me"),
            (Method::GET, "/v1/tasks"),
            (Method::GET, "/v1/tasks/{task_id}"),
            (Method::POST, "/v1/tasks/next"),
            (Method::POST, "/v1/tasks/{task_id}/claim"),
            (Method::POST, "/v1/tasks/{task_id}/renew"),
            (Method::POST, "/v1/tasks/{task_id}/release"),
            (Method::POST, "/v1/tasks/{task_id}/reports"),
            (Method::GET, "/v1/agents/me/signals"),
            (Method::GET, "/v1/tasks/{task_id}/secrets"),
            (Method::GET, "/v1/tasks/{task_id}/environment"),
            (Method::GET, "/v1/tasks/{task_id}/parcel"),
            (Method::POST, "/v1/tasks/{task_id}/environment/changes"),
            (Method::GET, "/v1/tasks/{task_id}/skills"),
            (Method::GET, "/v1/tasks/{task_id}/instructions"),
            (Method::POST, "/v1/tasks/{task_id}/changes"),
            (Method::POST, "/v1/tasks/{task_id}/proposals"),
            // A planner splits a task from the plan task it holds; storage
            // checks the duty, the limits, and the lease.
            (Method::POST, "/v1/tasks/{task_id}/split"),
            (Method::POST, "/v1/tasks/{task_id}/needs-split"),
            (Method::GET, "/v1/limits"),
            // A tester or a reviewer reports its result here: without it no
            // agent approval or test can be recorded.
            (Method::POST, "/v1/tasks/{task_id}/verification"),
            (Method::PUT, "/v1/runner-hosts/{host_id}"),
            (Method::PUT, "/v1/runner-hosts/{host_id}/availability"),
            (Method::GET, "/v1/changes"),
            (Method::GET, "/v1/changes/{change_id}"),
            (Method::GET, "/v1/changes/{change_id}/integration"),
            (Method::GET, "/v1/changes/{change_id}/diff"),
            (Method::GET, "/v1/changes/{change_id}/verification"),
        ] {
            assert!(agent_may_call(&method, route), "{method} {route}");
        }
        for (method, route) in [
            (Method::POST, "/v1/tasks"),
            (Method::POST, "/v1/connections/{connection_id}/issues"),
            (Method::GET, "/v1/tasks/{task_id}/proposals"),
            (
                Method::POST,
                "/v1/tasks/{task_id}/proposals/{proposal_id}/accept",
            ),
            (Method::DELETE, "/v1/tasks/{task_id}"),
            (Method::PATCH, "/v1/tasks/{task_id}"),
            (Method::GET, "/v1/connections/{connection_id}"),
            (Method::PUT, "/v1/repositories/{repository_id}/connection"),
            (Method::PATCH, "/v1/agents/{agent_id}"),
            (Method::PATCH, "/v1/projects/{project_id}"),
            (Method::PATCH, "/v1/repositories/{repository_id}"),
            (Method::GET, "/v1/repositories/{repository_id}/head"),
            (Method::POST, "/v1/tenants"),
            (Method::GET, "/v1/me/preferences"),
            (Method::PUT, "/v1/me/preferences"),
            (Method::GET, "/v1/tasks/{task_id}/split-proposals"),
            (
                Method::POST,
                "/v1/tasks/{task_id}/split-proposals/{proposal_id}/answer",
            ),
            (Method::PATCH, "/v1/organizations/{organization_id}"),
            (Method::PATCH, "/v1/users/{user_id}"),
            (Method::PATCH, "/v1/groups/{group_id}"),
            (Method::PATCH, "/v1/connections/{connection_id}"),
            (Method::POST, "/v1/groups/{group_id}/move"),
            (Method::GET, "/v1/projects/{project_id}/move"),
            (Method::POST, "/v1/projects/{project_id}/move"),
            (Method::GET, "/v1/repositories/{repository_id}/move"),
            (Method::POST, "/v1/repositories/{repository_id}/move"),
            (Method::GET, "/v1/dependencies"),
            (
                Method::PUT,
                "/v1/tasks/{task_id}/dependencies/{depends_on_task_id}",
            ),
            (
                Method::DELETE,
                "/v1/tasks/{task_id}/dependencies/{depends_on_task_id}",
            ),
            (Method::POST, "/v1/changes/{change_id}/approve"),
            (Method::POST, "/v1/changes/{change_id}/reject"),
            (Method::POST, "/v1/tasks/{task_id}/requeue"),
            (Method::GET, "/v1/reports/interventions"),
            (Method::GET, "/v1/dead-letters"),
            (Method::POST, "/v1/dead-letters/{delivery_id}/retry"),
            (Method::GET, "/v1/logs"),
            (Method::GET, "/v1/events"),
            (Method::PUT, "/v1/tags/{resource}/{id}/{key}"),
            (Method::GET, "/v1/projects/{project_id}/secrets"),
            (Method::PUT, "/v1/projects/{project_id}/secrets/{name}"),
            (Method::DELETE, "/v1/projects/{project_id}/secrets/{name}"),
            (Method::GET, "/v1/organizations/{organization_id}/secrets"),
            (Method::GET, "/v1/users/{user_id}/secrets"),
            (Method::DELETE, "/v1/tags/{resource}/{id}/{key}"),
            (Method::GET, "/v1/runner-hosts"),
            (Method::GET, "/v1/runner-hosts/{host_id}"),
            (Method::PUT, "/v1/runner-hosts/{host_id}/trust"),
            (Method::GET, "/v1/projects/{project_id}/placement-policy"),
            (Method::PUT, "/v1/projects/{project_id}/placement-policy"),
            (Method::POST, "/v1/projects/{project_id}/placement/simulate"),
            (Method::GET, "/v1/guardrails/{scope}/{id}"),
            (Method::PUT, "/v1/guardrails/{scope}/{id}"),
            (Method::POST, "/v1/guardrails/validate"),
            (Method::POST, "/v1/guardrails/simulate"),
            (Method::GET, ""),
        ] {
            assert!(!agent_may_call(&method, route), "{method} {route}");
        }
    }

    fn claims(kind: TokenKind, id: Option<Uuid>, project: Option<ProjectId>) -> AccessClaims {
        AccessClaims {
            iss: "http://identity.test/identity".to_owned(),
            aud: "io.magentos".to_owned(),
            sub: AccessClaims::subject(kind, id),
            iat: 0,
            exp: 0,
            jti: Uuid::new_v4(),
            kind,
            sid: None,
            project,
            idp: None,
            recovery: false,
            instance_role: None,
            act: None,
            scopes: Vec::new(),
        }
    }

    #[test]
    fn an_agent_token_must_name_its_agent_and_project() {
        let (agent, project) = (Uuid::new_v4(), ProjectId(Uuid::new_v4()));

        assert!(matches!(
            principal(&claims(TokenKind::Agent, Some(agent), Some(project))),
            Ok(Principal::Agent(found)) if found.agent_id.0 == agent && found.project_id == project
        ));
        assert!(principal(&claims(TokenKind::Agent, Some(agent), None)).is_err());
        assert!(principal(&claims(TokenKind::Agent, None, Some(project))).is_err());
        assert!(
            principal(&claims(TokenKind::Service, Some(agent), None)).is_err(),
            "a service token reaches no control-plane route"
        );
        assert!(matches!(
            principal(&claims(TokenKind::Operator, None, None)),
            Ok(Principal::Operator)
        ));
    }
}
