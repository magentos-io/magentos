//! Caller-selected user extraction shared by audited mutation endpoints.

use axum::{extract::FromRequestParts, http::request::Parts};
use magentos_contracts::{ACTOR_HEADER, UserId};
use uuid::Uuid;

use crate::error::ApiError;

/// User the caller claims to act as, recorded on audit events.
///
/// The API has no authentication yet, so this is unverified: use it to label
/// records, never to make an access decision.
pub(crate) struct Actor(pub(crate) Option<UserId>);

impl<S: Send + Sync> FromRequestParts<S> for Actor {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(value) = parts.headers.get(ACTOR_HEADER) else {
            return Ok(Self(None));
        };
        let user_id = value
            .to_str()
            .ok()
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or_else(|| ApiError::Validation(format!("{ACTOR_HEADER} must be a user UUID")))?;
        Ok(Self(Some(UserId(user_id))))
    }
}

#[cfg(test)]
mod tests {
    use axum::{extract::FromRequestParts, http::Request};
    use magentos_contracts::ACTOR_HEADER;
    use uuid::Uuid;

    use super::Actor;
    use crate::error::ApiError;

    async fn extract(header: Option<&str>) -> Result<Actor, ApiError> {
        let mut request = Request::builder();
        if let Some(value) = header {
            request = request.header(ACTOR_HEADER, value);
        }
        let (mut parts, ()) = request.body(()).unwrap().into_parts();
        Actor::from_request_parts(&mut parts, &()).await
    }

    #[tokio::test]
    async fn the_actor_is_optional() {
        assert!(extract(None).await.unwrap().0.is_none());
    }

    #[tokio::test]
    async fn accepts_a_user_uuid() {
        let id = Uuid::new_v4();

        let actor = extract(Some(&id.to_string())).await.unwrap();

        assert_eq!(actor.0.unwrap().0, id);
    }

    #[tokio::test]
    async fn rejects_a_malformed_user() {
        assert!(matches!(
            extract(Some("not-a-uuid")).await,
            Err(ApiError::Validation(_))
        ));
    }
}
