//! `/v1/kits/*`: the catalog of language packs, each scope's kit settings,
//! and the profile a run would have. The rules are
//! `magentos_domain::{catalog, run_profile}`'s.

use std::collections::BTreeSet;

use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use magentos_contracts::{
    AccessScope, KitCatalogResponse, KitLayersResponse, Params, Principal, ProfileRequest,
    ProfileResponse, ScopeRef, SetKitSettingsRequest, ToolRef, ToolSummary, access_capability,
};
use magentos_domain::{
    catalog::RepoFacts,
    run_profile::{ProfileInput, permits, resolve},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `GET /catalog`: the packs, presets, and tools the deployment knows.
pub(crate) async fn catalog(State(state): State<AppState>) -> impl IntoResponse {
    let catalog = state.catalog();
    Json(KitCatalogResponse {
        packs: catalog.packs().map(|pack| pack.summary()).collect(),
        presets: catalog.presets().clone(),
        tools: catalog
            .tools()
            .map(|tool| ToolSummary {
                name: tool.name.clone(),
                version: tool.version.clone(),
                platforms: tool
                    .downloads
                    .iter()
                    .map(|download| download.platform.clone())
                    .collect(),
            })
            .collect(),
    })
}

/// `POST /reload`: reads the operator's catalog documents again.
pub(crate) async fn reload(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let catalog = state.reload_catalog().map_err(|message| {
        ApiError::validation(magentos_contracts::ValidationError::InvalidKit(message))
    })?;
    Ok(Json(KitCatalogResponse {
        packs: catalog.packs().map(|pack| pack.summary()).collect(),
        presets: catalog.presets().clone(),
        tools: Vec::new(),
    }))
}

/// Which scope a read is about.
#[derive(Deserialize)]
pub(crate) struct ScopeQuery {
    scope: Option<AccessScope>,
    id: Option<Uuid>,
}

impl ScopeQuery {
    fn scope(&self) -> ScopeRef {
        ScopeRef {
            scope: self.scope.unwrap_or(AccessScope::Deployment),
            id: self.id,
        }
    }
}

/// `GET /settings`: a scope's latest settings, or none as version 0.
pub(crate) async fn get_settings(
    State(state): State<AppState>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_kit_settings(query.scope()).await?))
}

/// `GET /layers`: the settings of the scope and every scope above it.
pub(crate) async fn layers(
    State(state): State<AppState>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(KitLayersResponse {
        layers: state.store.kit_settings_chain(query.scope()).await?,
    }))
}

/// `PUT /settings`: sets a scope's settings; they may only narrow.
pub(crate) async fn set_settings(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SetKitSettingsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let catalog = state.catalog();
    Ok(Json(
        state
            .store
            .set_kit_settings(
                &caller,
                request.scope,
                request.settings,
                &catalog,
                &idempotency_key,
            )
            .await?,
    ))
}

/// `POST /profile`: what a run in a repository would be, and whether a
/// command would be allowed in it. An agent asks about its own project.
pub(crate) async fn profile(
    State(state): State<AppState>,
    Caller(caller): Caller,
    ApiJson(request): ApiJson<ProfileRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let scope = ScopeRef::repository(request.repository);
    let chain = state.store.scope_chain(scope).await?;
    if let Principal::Agent(agent) = caller
        && !chain.covers(&ScopeRef::project(agent.project_id.0))
    {
        return Err(ApiError::Forbidden(
            "an agent asks about the repositories of its own project".into(),
        ));
    }
    let layers = state.store.kit_layers(scope).await?;
    let catalog = state.catalog();
    let facts = RepoFacts {
        files: request.files.iter().cloned().collect(),
        extensions: request
            .extensions
            .iter()
            .map(|extension| extension.to_ascii_lowercase())
            .collect(),
    };
    let baked: BTreeSet<ToolRef> = BTreeSet::new();
    let profile = resolve(&ProfileInput {
        catalog: &catalog,
        layers: &layers,
        facts: &facts,
        repo: &request.repo,
        task: &request.task,
        baked: &baked,
    })
    .map_err(|error| {
        ApiError::validation(magentos_contracts::ValidationError::InvalidKit(
            error.to_string(),
        ))
    })?;
    // What `exec.any` the caller really holds decides the check; an agent
    // does not get to claim it.
    let has_any = match caller {
        Principal::Agent(_) => state
            .store
            .decide_access(
                &caller,
                access_capability::EXEC_ANY,
                &Params::none(),
                scope,
                state.shell_enabled,
                state.secrets.is_some(),
            )
            .await?
            .allowed,
        _ => request.exec_any,
    };
    let verdict = request
        .check
        .as_ref()
        .map(|argv| permits(&profile, argv, has_any));
    let tool_specs = profile
        .tools
        .iter()
        .filter_map(|resolved| catalog.tool(&resolved.tool.name, &resolved.tool.version))
        .cloned()
        .collect();
    Ok(Json(ProfileResponse {
        profile,
        verdict,
        tool_specs,
    }))
}
