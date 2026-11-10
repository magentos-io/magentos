//! The error every call reports, decoded from the API's error envelope.

use reqwest::{Response, StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Code for a call that got no answer because the API was not reached or did
/// not answer in time. A mutation's outcome is then unknown: retrying it with
/// the same idempotency key is safe.
pub const API_UNREACHABLE: &str = "API_UNREACHABLE";
/// Code for arguments a caller refuses before calling the API; the API uses
/// the same code for requests that fail validation.
pub const VALIDATION_FAILED: &str = "VALIDATION_FAILED";
/// Code for an API answer this client cannot decode.
pub const INTERNAL_ERROR: &str = "INTERNAL_ERROR";

/// A failed call.
///
/// `code` is the API's error code exactly when the API answered; the client
/// adds only [`API_UNREACHABLE`], [`VALIDATION_FAILED`] for arguments its
/// caller refuses before calling the API, and [`INTERNAL_ERROR`].
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize)]
#[error("{code}: {message}")]
pub struct ApiError {
    /// Stable machine-readable code, such as `STALE_LEASE` or `NOT_FOUND`.
    pub code: String,
    /// Human-readable explanation.
    pub message: String,
    /// Whether the same call may succeed if retried later.
    pub retryable: bool,
    /// HTTP status of the API answer; absent when the API did not answer.
    pub http_status: Option<u16>,
    /// Seconds the API asked the caller to wait before retrying, if it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
    /// Key of the failed mutation. Retry with it when the outcome is uncertain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl ApiError {
    /// Arguments the caller refuses before calling the API.
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: VALIDATION_FAILED.to_owned(),
            message: message.into(),
            retryable: false,
            http_status: None,
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    pub(crate) fn unreachable(timed_out: bool) -> Self {
        let cause = if timed_out {
            "did not answer in time"
        } else {
            "could not be reached"
        };
        Self {
            code: API_UNREACHABLE.to_owned(),
            message: format!("the Magentos API {cause}"),
            retryable: true,
            http_status: None,
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    pub(crate) fn undecodable(status: StatusCode, what: &str) -> Self {
        Self {
            code: INTERNAL_ERROR.to_owned(),
            message: format!("the Magentos API answered {status} with {what}"),
            // A proxy in front of the API answers like this too.
            retryable: status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS,
            http_status: Some(status.as_u16()),
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    /// Reads a failed answer: the API's error envelope, or an
    /// [`INTERNAL_ERROR`] when the body is not one.
    pub(crate) async fn from_response(response: Response) -> Self {
        let status = response.status();
        let retry_after_seconds = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        let body = match response.bytes().await {
            Ok(body) => body,
            Err(error) => return Self::unreachable(error.is_timeout()),
        };
        match serde_json::from_slice::<ApiErrorBody>(&body) {
            Ok(envelope) => Self {
                code: envelope.code,
                message: envelope.message,
                retryable: envelope.retryable,
                http_status: Some(status.as_u16()),
                retry_after_seconds,
                idempotency_key: None,
            },
            Err(_) => Self::undecodable(status, "no error envelope"),
        }
    }

    /// Attaches the key of the mutation that failed.
    #[must_use]
    pub fn with_key(mut self, key: &str) -> Self {
        self.idempotency_key = Some(key.to_owned());
        self
    }
}

/// The API's error envelope.
#[derive(Deserialize)]
struct ApiErrorBody {
    code: String,
    message: String,
    retryable: bool,
}
