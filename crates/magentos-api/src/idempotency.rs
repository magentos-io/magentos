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
