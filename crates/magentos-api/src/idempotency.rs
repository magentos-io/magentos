//! `Idempotency-Key` header extraction shared by every mutation endpoint.

use axum::{extract::FromRequestParts, http::request::Parts};

use crate::error::ApiError;

const MAX_KEY_LENGTH: usize = 255;

/// Caller-supplied key that makes a mutation safe to retry.
pub(crate) struct IdempotencyKey(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKey {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let key = parts
            .headers
            .get("idempotency-key")
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::Validation("Idempotency-Key header is required".to_owned()))?;

        if key.len() > MAX_KEY_LENGTH {
            return Err(ApiError::Validation(format!(
                "Idempotency-Key must be at most {MAX_KEY_LENGTH} characters"
            )));
        }

        Ok(Self(key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use axum::{extract::FromRequestParts, http::Request};

    use super::{IdempotencyKey, MAX_KEY_LENGTH};
    use crate::error::ApiError;

    async fn extract(header: Option<&str>) -> Result<IdempotencyKey, ApiError> {
        let mut request = Request::builder();
        if let Some(value) = header {
            request = request.header("Idempotency-Key", value);
        }
        let (mut parts, ()) = request.body(()).unwrap().into_parts();
        IdempotencyKey::from_request_parts(&mut parts, &()).await
    }

    #[tokio::test]
    async fn accepts_a_present_key() {
        let key = extract(Some("claim-001")).await.ok().unwrap();

        assert_eq!(key.0, "claim-001");
    }

    #[tokio::test]
    async fn accepts_a_key_at_the_length_limit() {
        assert!(extract(Some(&"k".repeat(MAX_KEY_LENGTH))).await.is_ok());
    }

    #[tokio::test]
    async fn rejects_a_missing_key() {
        assert!(matches!(extract(None).await, Err(ApiError::Validation(_))));
    }

    #[tokio::test]
    async fn rejects_an_empty_key() {
        assert!(matches!(
            extract(Some("")).await,
            Err(ApiError::Validation(_))
        ));
    }

    #[tokio::test]
    async fn rejects_a_key_over_the_length_limit() {
        let too_long = "k".repeat(MAX_KEY_LENGTH + 1);

        assert!(matches!(
            extract(Some(&too_long)).await,
            Err(ApiError::Validation(_))
        ));
    }
}
