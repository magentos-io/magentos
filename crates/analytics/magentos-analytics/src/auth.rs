//! Who calls, and which facts they may read.
//!
//! Callers present the identity service's access tokens, or a credential it
//! exchanges for one, as every service does. Every fact belongs to a project,
//! so a caller's [`Scope`] is the set of projects it may read.

use std::sync::Arc;

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{Method, header, request::Parts},
};
use magentos_auth_token::{
    AccessClaims, AuthenticateError, Authenticator, InstanceRole, TokenKind,
};
use magentos_contracts::{ProjectId, capability};

use crate::error::AnalyticsError;

/// The facts a caller may read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// Every project: the operator and administrators.
    Deployment,
    /// One project: an agent reads its own project's facts.
    Project(ProjectId),
}

impl Scope {
    /// The scope `claims` grant, or why they grant none. Members read nothing
    /// until organisation roles say which projects are theirs.
    pub fn of(claims: &AccessClaims) -> Result<Self, AnalyticsError> {
        match claims.kind {
            TokenKind::Operator => Ok(Self::Deployment),
            TokenKind::User if claims.instance_role == Some(InstanceRole::Admin) => {
                Ok(Self::Deployment)
            }
            TokenKind::User => Err(AnalyticsError::Forbidden(
                "analytics is for administrators and agents".to_owned(),
            )),
            TokenKind::Agent => claims.project.map(Self::Project).ok_or_else(|| {
                AnalyticsError::Unauthenticated("an agent token names its project".to_owned())
            }),
            // Every project, to read only: see `Caller`.
            TokenKind::Service if claims.has_scope(capability::ANALYTICS_READ) => {
                Ok(Self::Deployment)
            }
            TokenKind::Service => Err(AnalyticsError::Forbidden(
                "this service key may not read analytics".to_owned(),
            )),
        }
    }

    /// The one project this scope is limited to, if it is.
    pub fn project(self) -> Option<ProjectId> {
        match self {
            Self::Deployment => None,
            Self::Project(project) => Some(project),
        }
    }
}

/// The authenticated caller of a request.
#[derive(Clone, Debug)]
pub struct Caller {
    /// What its token says.
    pub claims: AccessClaims,
    /// What it may read.
    pub scope: Scope,
}

impl<S> FromRequestParts<S> for Caller
where
    Arc<Authenticator>: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AnalyticsError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let bearer = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                AnalyticsError::Unauthenticated("a bearer token is required".to_owned())
            })?;
        let claims = Arc::<Authenticator>::from_ref(state)
            .authenticate(bearer)
            .await
            .map_err(|error| match error {
                AuthenticateError::Unavailable(_) => AnalyticsError::IdentityUnavailable,
                error => AnalyticsError::Unauthenticated(error.to_string()),
            })?;
        let scope = Scope::of(&claims)?;
        // A service reads, and nothing else: answers, the catalog, and
        // estimates, never a definition, an alert rule, a price, or ingest.
        let reads = parts.method == Method::GET
            || (parts.method == Method::POST && parts.uri.path().ends_with("/v1/query"));
        if claims.kind == TokenKind::Service && !reads {
            return Err(AnalyticsError::Forbidden(
                "a service key only reads analytics".to_owned(),
            ));
        }
        Ok(Self { claims, scope })
    }
}
