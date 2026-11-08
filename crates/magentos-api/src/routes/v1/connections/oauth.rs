//! Browser-based OAuth connection handlers.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{
    CompleteOAuthConnectionRequest, StartOAuthConnectionRequest, validate_required,
};
use serde::Deserialize;

use crate::{error::ApiError, state::AppState};

/// Starts a PKCE authorization and returns a provider authorization URL.
pub(crate) async fn authorize(
    State(state): State<AppState>,
    Json(request): Json<StartOAuthConnectionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    state.connection_providers.validate_connection(
        &request.provider,
        magentos_contracts::ConnectionAuthMethod::OAuth,
        &request.provider_config,
    )?;
    let configuration = state
        .oauth_provider_configuration(&request.provider)
        .await?;
    let response = state
        .store
        .start_oauth_authorization(request, &configuration)
        .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// Exchanges a localhost-captured OAuth code and creates the encrypted connection.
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
    let configuration = state
        .oauth_provider_configuration(&pending.connection.provider)
        .await?;
    let token = state
        .http
        .post(configuration.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", configuration.client_id.as_str()),
            ("client_secret", configuration.client_secret.as_str()),
            ("code", request.code.as_str()),
            ("redirect_uri", configuration.redirect_uri.as_str()),
            ("code_verifier", pending.code_verifier.as_str()),
        ])
        .send()
        .await
        .map_err(ApiError::OAuthExchange)?
        .error_for_status()
        .map_err(ApiError::OAuthExchange)?
        .json::<TokenResponse>()
        .await
        .map_err(ApiError::OAuthExchange)?;
    let mut connection = pending.connection;
    connection.credential = Some(token.access_token);
    let connection = state.store.create_oauth_connection(connection).await?;
    Ok((StatusCode::CREATED, Json(connection)))
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}
