//! OAuth connection handlers: the browser authorization flow and the device
//! flow. The API exchanges every code and device code itself, so the provider's
//! tokens never reach a client.

use std::time::Duration;

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{
    CompleteOAuthConnectionRequest, ConnectionAuthMethod, DeviceAuthorizationPollResponse,
    DeviceAuthorizationResponse, DevicePollStatus, PollDeviceAuthorizationRequest,
    StartDeviceAuthorizationRequest, StartOAuthConnectionRequest, validate_required,
};
use magentos_storage::DevicePoll;
use reqwest::header::ACCEPT;
use serde::Deserialize;
use url::Url;

use crate::{error::ApiError, state::AppState};

/// Longest the API waits for a provider's token or device endpoint.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(15);
/// The grant a device code is exchanged with.
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Polling interval used when a provider names none, in seconds.
const DEFAULT_DEVICE_INTERVAL: u32 = 5;
/// Seconds the code lives when a provider names no lifetime.
const DEFAULT_DEVICE_LIFETIME: u32 = 900;

/// Starts a PKCE authorization and returns a provider authorization URL.
pub(crate) async fn authorize(
    State(state): State<AppState>,
    Json(request): Json<StartOAuthConnectionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    state.connection_providers.validate_connection(
        &request.provider,
        ConnectionAuthMethod::OAuth,
        &request.provider_config,
    )?;
    let configuration = state
        .oauth_provider_configuration(&request.provider, request.client)
        .await?;
    let response = state
        .store
        .start_oauth_authorization(request, &configuration)
        .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// Exchanges a captured OAuth code and creates the encrypted connection.
pub(crate) async fn complete(
    State(state): State<AppState>,
    Json(request): Json<CompleteOAuthConnectionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("state", &request.state).map_err(ApiError::validation)?;
    validate_required("code", &request.code).map_err(ApiError::validation)?;
    let pending = state
        .store
        .consume_oauth_authorization(&request.state)
        .await?;
    // The exchange must repeat the redirect URI of the client that began the
    // flow, which is not necessarily the one a later request would name.
    let configuration = state
        .oauth_provider_configuration(&pending.connection.provider, pending.client)
        .await?;
    let reply = request_token(
        &state,
        configuration.token_url.clone(),
        &[
            ("grant_type", "authorization_code"),
            ("client_id", configuration.client_id.as_str()),
            ("client_secret", configuration.client_secret.as_str()),
            ("code", request.code.as_str()),
            ("redirect_uri", configuration.redirect_uri.as_str()),
            ("code_verifier", pending.code_verifier.as_str()),
        ],
    )
    .await?;
    let access_token = match reply {
        TokenReply::Granted(access_token) => access_token,
        TokenReply::Refused { error, .. } => {
            return Err(ApiError::validation(format!(
                "the provider refused the authorization code: {error}"
            )));
        }
    };
    let mut connection = pending.connection;
    connection.credential = Some(access_token);
    let connection = state.store.create_oauth_connection(connection).await?;
    Ok((StatusCode::CREATED, Json(connection)))
}

/// Asks the provider for a device code and returns what the operator must do.
pub(crate) async fn start_device(
    State(state): State<AppState>,
    Json(request): Json<StartDeviceAuthorizationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    state.connection_providers.validate_connection(
        &request.provider,
        ConnectionAuthMethod::OAuth,
        &request.provider_config,
    )?;
    // The device flow belongs to the OAuth app of the command line and the
    // terminal console; it needs no secret and no redirect.
    let configuration = state
        .oauth_provider_configuration(&request.provider, magentos_contracts::OAuthClient::Cli)
        .await?;
    let url = AppState::device_code_url(&request.provider, &configuration)?;

    let issued = state
        .http
        .post(url)
        .header(ACCEPT, "application/json")
        .timeout(PROVIDER_TIMEOUT)
        .form(&[
            ("client_id", configuration.client_id.as_str()),
            ("scope", configuration.scopes.join(" ").as_str()),
        ])
        .send()
        .await
        .map_err(ApiError::OAuthExchange)?
        .error_for_status()
        .map_err(ApiError::OAuthExchange)?
        .json::<DeviceCodeReply>()
        .await
        .map_err(ApiError::OAuthExchange)?;
    let (Some(device_code), Some(user_code), Some(verification_uri)) = (
        issued.device_code,
        issued.user_code,
        issued.verification_uri,
    ) else {
        return Err(device_error(issued.error.as_deref()));
    };
    let interval = issued
        .interval
        .unwrap_or(DEFAULT_DEVICE_INTERVAL)
        .clamp(1, 60);
    let expires_in = issued.expires_in.unwrap_or(DEFAULT_DEVICE_LIFETIME);
    let verification_uri = verification_uri
        .parse::<Url>()
        .map_err(|_| ApiError::OAuthConfiguration("the provider sent an invalid URL".into()))?;

    let id = state
        .store
        .start_device_authorization(request, &device_code, interval, expires_in)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(DeviceAuthorizationResponse {
            id,
            user_code,
            verification_uri,
            expires_in,
            interval,
        }),
    ))
}

/// Asks whether the operator has agreed, and creates the connection when they
/// have.
///
/// A poll before the interval has passed is answered without calling the
/// provider, so a client that polls too fast cannot get the app throttled.
pub(crate) async fn poll_device(
    State(state): State<AppState>,
    Json(request): Json<PollDeviceAuthorizationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let pending = match state.store.begin_device_poll(request.id).await? {
        DevicePoll::TooSoon { interval } => {
            return Ok(Json(DeviceAuthorizationPollResponse {
                status: DevicePollStatus::Pending,
                interval,
                connection: None,
            }));
        }
        DevicePoll::Ready(pending) => pending,
    };
    let configuration = state
        .oauth_provider_configuration(
            &pending.connection.provider,
            magentos_contracts::OAuthClient::Cli,
        )
        .await?;
    let reply = request_token(
        &state,
        configuration.token_url.clone(),
        &[
            ("grant_type", DEVICE_GRANT),
            ("client_id", configuration.client_id.as_str()),
            ("device_code", pending.device_code.as_str()),
        ],
    )
    .await?;

    match reply {
        TokenReply::Granted(access_token) => {
            let mut connection = pending.connection;
            connection.credential = Some(access_token);
            let connection = state
                .store
                .complete_device_authorization(request.id, connection)
                .await?;
            Ok(Json(DeviceAuthorizationPollResponse {
                status: DevicePollStatus::Completed,
                interval: pending.interval,
                connection: Some(connection),
            }))
        }
        TokenReply::Refused { error, interval } => match error.as_str() {
            "authorization_pending" => Ok(Json(DeviceAuthorizationPollResponse {
                status: DevicePollStatus::Pending,
                interval: pending.interval,
                connection: None,
            })),
            "slow_down" => {
                // The provider names the new interval; otherwise add the five
                // seconds the device flow specification asks for.
                let interval = interval.unwrap_or(pending.interval + 5).clamp(1, 60);
                state
                    .store
                    .slow_down_device_authorization(request.id, interval)
                    .await?;
                Ok(Json(DeviceAuthorizationPollResponse {
                    status: DevicePollStatus::SlowDown,
                    interval,
                    connection: None,
                }))
            }
            other => {
                // Refused, expired, or unusable: the code can never succeed.
                state.store.abandon_device_authorization(request.id).await?;
                Err(device_error(Some(other)))
            }
        },
    }
}

/// Sends a form to a provider's token endpoint and reads either answer.
///
/// Providers answer a refusal with `200` and an `error` field, so a refusal
/// is a value the caller interprets, not a failed call. `Accept` asks for JSON
/// because GitHub's endpoint answers in a form-encoded body otherwise.
async fn request_token(
    state: &AppState,
    url: Url,
    form: &[(&str, &str)],
) -> Result<TokenReply, ApiError> {
    let body = state
        .http
        .post(url)
        .header(ACCEPT, "application/json")
        .timeout(PROVIDER_TIMEOUT)
        .form(form)
        .send()
        .await
        .map_err(ApiError::OAuthExchange)?
        .error_for_status()
        .map_err(ApiError::OAuthExchange)?
        .json::<TokenBody>()
        .await
        .map_err(ApiError::OAuthExchange)?;
    Ok(match body.access_token {
        Some(token) if !token.is_empty() => TokenReply::Granted(token),
        _ => TokenReply::Refused {
            error: body.error.unwrap_or_else(|| "unknown_error".to_owned()),
            interval: body.interval,
        },
    })
}

/// What the operator or the deployment must do about a provider's refusal.
fn device_error(error: Option<&str>) -> ApiError {
    match error {
        Some("device_flow_disabled") => ApiError::OAuthConfiguration(
            "the provider's OAuth app does not allow the device flow: enable it in the app's settings"
                .to_owned(),
        ),
        Some("expired_token" | "token_expired") => {
            ApiError::validation("the code expired before it was entered; start again")
        }
        Some("access_denied") => {
            ApiError::validation("the authorization was refused at the provider")
        }
        Some(other) => ApiError::validation(format!(
            "the provider refused the device authorization: {other}"
        )),
        None => ApiError::validation("the provider sent no device code"),
    }
}

enum TokenReply {
    Granted(String),
    Refused {
        error: String,
        interval: Option<u32>,
    },
}

#[derive(Deserialize)]
struct TokenBody {
    access_token: Option<String>,
    error: Option<String>,
    interval: Option<u32>,
}

#[derive(Deserialize)]
struct DeviceCodeReply {
    device_code: Option<String>,
    user_code: Option<String>,
    verification_uri: Option<String>,
    expires_in: Option<u32>,
    interval: Option<u32>,
    error: Option<String>,
}
