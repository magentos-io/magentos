//! Who calls a Git route. Git sends the token as the password of Basic
//! authentication; a Bearer header works too. Either an access token or a
//! credential the identity service exchanges, as on `/v1`.

use axum::http::{HeaderMap, header::AUTHORIZATION};
use base64::{Engine, engine::general_purpose::STANDARD};
use magentos_contracts::{AgentPrincipal, Principal};

use super::error::GitError;
use crate::state::AppState;

/// The authenticated caller of a Git route.
#[derive(Clone, Copy, Debug)]
pub(crate) enum GitCaller {
    /// An agent, which reads the repositories of its project and pushes the
    /// branches of the leases it holds.
    Agent(AgentPrincipal),
    /// The operator, which may read any repository and push nothing.
    Operator,
}

pub(crate) async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<GitCaller, GitError> {
    let token = presented_token(headers)
        .ok_or(GitError::Unauthenticated("a Magentos token is required"))?;
    let claims = state
        .authenticator
        .authenticate(&token)
        .await
        .map_err(|error| match crate::auth::authentication_error(error) {
            crate::error::ApiError::Unauthenticated(_) => {
                GitError::Unauthenticated("the Magentos token is not valid")
            }
            other => GitError::Api(other),
        })?;
    match crate::auth::principal(&claims).map_err(GitError::Api)? {
        Principal::Operator => Ok(GitCaller::Operator),
        Principal::User(user) if user.admin => Ok(GitCaller::Operator),
        Principal::Agent(agent) => Ok(GitCaller::Agent(agent)),
        Principal::User(_) | Principal::Worker => {
            Err(GitError::Unauthenticated("the Magentos token is not valid"))
        }
    }
}

fn presented_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let token = if let Some(encoded) = value.strip_prefix("Basic ") {
        let decoded = STANDARD.decode(encoded.trim()).ok()?;
        let pair = String::from_utf8(decoded).ok()?;
        // The user name is free: Git asks for one, Magentos ignores it.
        pair.split_once(':')?.1.to_owned()
    } else {
        value.strip_prefix("Bearer ")?.to_owned()
    };
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn the_token_is_the_basic_password_or_the_bearer() {
        let basic = format!("Basic {}", STANDARD.encode("agent:mag_abc"));

        assert_eq!(
            presented_token(&headers(&basic)).as_deref(),
            Some("mag_abc")
        );
        assert_eq!(
            presented_token(&headers("Bearer mag_abc")).as_deref(),
            Some("mag_abc")
        );
    }

    #[test]
    fn a_missing_or_empty_token_is_no_token() {
        for value in [
            format!("Basic {}", STANDARD.encode("agent:")),
            format!("Basic {}", STANDARD.encode("no-colon")),
            "Basic !!!".to_owned(),
            "Bearer  ".to_owned(),
            "Token mag_abc".to_owned(),
        ] {
            assert_eq!(presented_token(&headers(&value)), None, "{value}");
        }
        assert_eq!(presented_token(&HeaderMap::new()), None);
    }
}
