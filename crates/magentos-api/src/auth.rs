//! Bearer-token authentication, the route policy, and change attribution.
//!
//! Every `/v1` request carries `Authorization: Bearer <token>`. The operator
//! token comes from the deployment (`MAGENTOS_OPERATOR_TOKEN`) and is compared
//! by hash; any other token must be an agent token stored in PostgreSQL. An
//! agent may only call the routes in [`agent_may_call`], and only on its own
//! project, which storage enforces.
//!
//! Who acts comes from the token alone: no header names a user.

use axum::{
    extract::{FromRequestParts, MatchedPath, Request, State},
    http::{HeaderMap, Method, header::AUTHORIZATION, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use magentos_contracts::{AgentPrincipal, Principal, UserId};
use magentos_storage::{ChangeContext, with_change_context};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{error::ApiError, state::AppState};

const REQUEST_ID_HEADER: &str = "x-request-id";
const MAX_REQUEST_ID_LENGTH: usize = 128;
/// Shortest operator token the API accepts at startup.
pub const MIN_OPERATOR_TOKEN_LENGTH: usize = 32;

/// SHA-256 of the operator token, so the token itself is not kept in memory
/// longer than startup and is compared in constant time.
#[derive(Clone)]
pub(crate) struct OperatorToken([u8; 32]);

impl OperatorToken {
    /// Hashes a configured operator token.
    pub(crate) fn new(token: &str) -> Self {
        Self(Sha256::digest(token.as_bytes()).into())
    }

    pub(crate) fn matches(&self, presented: &str) -> bool {
        let presented: [u8; 32] = Sha256::digest(presented.as_bytes()).into();
        presented.ct_eq(&self.0).into()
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
            | ("POST", "/tasks/{task_id}/changes")
            | ("GET", "/changes")
            | ("GET", "/changes/{change_id}")
            | ("GET", "/changes/{change_id}/integration")
            | ("GET", "/changes/{change_id}/diff")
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
    let principal = if state.operator_token.matches(token) {
        Principal::Operator
    } else {
        let agent = state
            .store
            .authenticate_agent(token)
            .await?
            .ok_or_else(|| ApiError::Unauthenticated("the bearer token is not valid".into()))?;
        let route = parts
            .extensions
            .get::<MatchedPath>()
            .map_or("", MatchedPath::as_str);
        if !agent_may_call(&parts.method, route) {
            return Err(ApiError::Forbidden(
                "this operation requires the operator token".into(),
            ));
        }
        Principal::Agent(agent)
    };

    // Clients may supply this header, so it is only a correlation label.
    let request_id = parts
        .headers
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= MAX_REQUEST_ID_LENGTH)
        .map(str::to_owned);
    parts.extensions.insert(principal);
    let context = ChangeContext {
        principal: Some(principal),
        request_id,
    };
    Ok((context, Request::from_parts(parts, body)))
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
            Principal::Operator | Principal::Worker => None,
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
            Principal::Operator | Principal::Worker => Err(ApiError::Forbidden(
                "only an agent token can hold a lease or propose a change".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::{OperatorToken, agent_may_call};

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
            (Method::POST, "/v1/tasks/{task_id}/changes"),
            (Method::GET, "/v1/changes"),
            (Method::GET, "/v1/changes/{change_id}"),
            (Method::GET, "/v1/changes/{change_id}/integration"),
            (Method::GET, "/v1/changes/{change_id}/diff"),
        ] {
            assert!(agent_may_call(&method, route), "{method} {route}");
        }
        for (method, route) in [
            (Method::POST, "/v1/tasks"),
            (Method::DELETE, "/v1/tasks/{task_id}"),
            (Method::PATCH, "/v1/tasks/{task_id}"),
            (Method::GET, "/v1/connections/{connection_id}"),
            (Method::PUT, "/v1/repositories/{repository_id}/connection"),
            (Method::POST, "/v1/agents/{agent_id}/tokens"),
            (Method::PATCH, "/v1/agents/{agent_id}"),
            (Method::PATCH, "/v1/projects/{project_id}"),
            (Method::PATCH, "/v1/repositories/{repository_id}"),
            (Method::GET, "/v1/repositories/{repository_id}/head"),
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
            (Method::PUT, "/v1/tags/{resource}/{id}/{key}"),
            (Method::DELETE, "/v1/tags/{resource}/{id}/{key}"),
            (Method::GET, ""),
        ] {
            assert!(!agent_may_call(&method, route), "{method} {route}");
        }
    }

    #[test]
    fn the_operator_token_is_compared_exactly() {
        let token = OperatorToken::new("operator-secret");

        assert!(token.matches("operator-secret"));
        assert!(!token.matches("operator-secret "));
        assert!(!token.matches("operator-secreT"));
        assert!(!token.matches(""));
    }
}
