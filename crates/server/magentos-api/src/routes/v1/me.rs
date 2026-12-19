//! `GET /v1/me` handler.

use axum::{Json, extract::State, response::IntoResponse};
use magentos_contracts::{
    AGENT_PERMISSIONS, MODULE_SECRETS, MODULE_SHELL, MeResponse, Principal, USER_PERMISSIONS,
    capability,
};
use magentos_domain::{
    access::{Access, Registry},
    authorization::Grants,
};

use crate::{
    auth::{Caller, CallerGrants},
    policy::PER_RESOURCE,
    state::AppState,
};

/// Describes the caller, so a client can adapt to what it may do.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Caller(principal): Caller,
    CallerGrants(grants): CallerGrants,
) -> impl IntoResponse {
    Json(MeResponse {
        principal,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities(
            &principal,
            &grants,
            state.shell_enabled,
            state.secrets.is_some(),
        ),
    })
}

/// What the route policy lets the caller do: for a person, a permission held
/// everywhere, or held anywhere when handlers check it per resource; for an
/// agent, its fixed permissions. The web shell and secrets are offered only
/// when the deployment has them, and the shell only to whoever holds it on
/// the whole deployment.
fn capabilities(
    principal: &Principal,
    grants: &Grants,
    shell_enabled: bool,
    secrets_enabled: bool,
) -> Vec<String> {
    let offered = |permission: &str| match permission {
        capability::SHELL_USE => shell_enabled,
        capability::SECRET_MANAGE | capability::ENVIRONMENT_MANAGE | capability::TASK_SECRETS => {
            secrets_enabled
        }
        _ => true,
    };
    let permissions: Vec<&str> = match principal {
        Principal::Agent(_) => AGENT_PERMISSIONS.to_vec(),
        Principal::Worker => Vec::new(),
        Principal::Operator | Principal::User(_) => USER_PERMISSIONS
            .into_iter()
            .filter(|permission| {
                if PER_RESOURCE.contains(permission) {
                    grants.allows_somewhere(permission)
                } else {
                    grants.allows_everywhere(permission)
                }
            })
            .collect(),
    };
    // What the capability registry adds: requests, command execution, kits.
    // A person's grants alone decide the permissions a role can give: the
    // registry's defaults would offer what the route policy then refuses.
    let person = matches!(principal, Principal::Operator | Principal::User(_));
    let registry = Registry::built_in()
        .with_module(MODULE_SHELL, shell_enabled)
        .with_module(MODULE_SECRETS, secrets_enabled);
    let from_registry = Access::defaults_only(&registry).capabilities_of(principal);
    let mut all: Vec<String> = permissions
        .into_iter()
        .filter(|permission| offered(permission))
        .map(ToOwned::to_owned)
        .collect();
    for name in from_registry {
        let granted_by_role = person && USER_PERMISSIONS.contains(&name.as_str());
        if !granted_by_role && !all.contains(&name) {
            all.push(name);
        }
    }
    all
}

/// The person the caller is, for what is theirs alone.
fn own_user(caller: &Principal) -> Result<magentos_contracts::UserId, crate::error::ApiError> {
    match caller {
        Principal::User(user) => Ok(user.user_id),
        _ => Err(crate::error::ApiError::Forbidden(
            "preferences belong to a signed-in person".into(),
        )),
    }
}

/// `GET /v1/me/preferences`: the caller's preferences, or an empty document
/// when they set none.
pub(crate) async fn get_preferences(
    State(state): State<AppState>,
    Caller(caller): Caller,
) -> Result<impl IntoResponse, crate::error::ApiError> {
    let user = own_user(&caller)?;
    match state
        .store
        .get_document(
            magentos_contracts::DocumentKind::Preferences,
            magentos_contracts::ScopeRef::user(user.0),
            magentos_contracts::PREFERENCES_NAME,
        )
        .await
    {
        Ok(document) => Ok(Json(document)),
        Err(magentos_storage::StorageError::DocumentNotFound) => {
            Ok(Json(magentos_contracts::DocumentResponse {
                key: magentos_contracts::DocumentKey {
                    kind: magentos_contracts::DocumentKind::Preferences,
                    scope: magentos_contracts::ScopeRef::user(user.0),
                    name: magentos_contracts::PREFERENCES_NAME.to_owned(),
                },
                revision: 0,
                status: magentos_contracts::DocumentStatus::Approved,
                enforced: false,
                content_hash: String::new(),
                document: serde_json::json!({}),
                updated_by: None,
                updated_at: None,
            }))
        }
        Err(error) => Err(error.into()),
    }
}

/// `PUT /v1/me/preferences`: saves the caller's preferences as their next
/// revision. Only the caller edits them, and they need no approval.
pub(crate) async fn put_preferences(
    State(state): State<AppState>,
    Caller(caller): Caller,
    crate::idempotency::IdempotencyKey(idempotency_key): crate::idempotency::IdempotencyKey,
    crate::json::ApiJson(request): crate::json::ApiJson<magentos_contracts::SavePreferencesRequest>,
) -> Result<impl IntoResponse, crate::error::ApiError> {
    let user = own_user(&caller)?;
    let save = magentos_contracts::SaveDocumentRequest {
        scope: magentos_contracts::ScopeRef::user(user.0),
        document: request.document,
        expected_revision: request.expected_revision,
        enforced: None,
        reason: None,
    };
    Ok(Json(
        state
            .store
            .save_document(
                &caller,
                magentos_contracts::DocumentKind::Preferences,
                magentos_contracts::PREFERENCES_NAME,
                save,
                &idempotency_key,
            )
            .await?,
    ))
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{
        AgentId, AgentPrincipal, PredefinedRole, Principal, ProjectId, UserId, UserPrincipal,
        capability,
    };
    use magentos_domain::authorization::{Grant, GrantScope, GrantSource, Grants};
    use uuid::Uuid;

    use super::capabilities;

    fn agent() -> Principal {
        Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(Uuid::new_v4()),
        })
    }

    fn person() -> Principal {
        Principal::User(UserPrincipal {
            user_id: UserId(Uuid::new_v4()),
            admin: false,
        })
    }

    #[test]
    fn offers_the_shell_to_operators_only_when_enabled() {
        let has_shell = |principal, grants: &Grants, enabled| {
            capabilities(&principal, grants, enabled, false)
                .iter()
                .any(|name| name == capability::SHELL_USE)
        };

        assert!(has_shell(Principal::Operator, &Grants::operator(), true));
        assert!(!has_shell(Principal::Operator, &Grants::operator(), false));
        assert!(!has_shell(agent(), &Grants::default(), true));
        assert!(!has_shell(Principal::Worker, &Grants::default(), true));
        assert!(!has_shell(person(), &Grants::person(false, vec![]), true));
    }

    #[test]
    fn offers_secrets_only_with_a_secret_store() {
        let has = |principal, grants: &Grants, enabled, name: &str| {
            capabilities(&principal, grants, false, enabled)
                .iter()
                .any(|capability| capability == name)
        };
        let operator = Grants::operator();
        let none = Grants::default();

        assert!(has(
            Principal::Operator,
            &operator,
            true,
            capability::SECRET_MANAGE
        ));
        assert!(!has(
            Principal::Operator,
            &operator,
            true,
            capability::TASK_SECRETS
        ));
        assert!(!has(
            Principal::Operator,
            &operator,
            false,
            capability::SECRET_MANAGE
        ));
        assert!(has(agent(), &none, true, capability::TASK_SECRETS));
        assert!(!has(agent(), &none, true, capability::SECRET_MANAGE));
        assert!(!has(agent(), &none, false, capability::TASK_SECRETS));
        assert!(!has(
            Principal::Worker,
            &none,
            true,
            capability::SECRET_MANAGE
        ));
    }

    #[test]
    fn a_person_is_offered_reading_and_steering_where_they_own_a_project() {
        let reader = capabilities(&person(), &Grants::person(false, vec![]), true, true);
        let owner = capabilities(
            &person(),
            &Grants::person(
                false,
                vec![Grant {
                    role: PredefinedRole::Owner.into(),
                    scope: GrantScope::Project(ProjectId(Uuid::new_v4())),
                    source: GrantSource::ProjectOwner,
                }],
            ),
            true,
            true,
        );

        assert_eq!(
            reader,
            [
                capability::TASK_READ,
                capability::CHANGE_READ,
                capability::CODE_READ,
                capability::CATALOG_READ,
            ]
        );
        assert_eq!(
            owner,
            [
                capability::TASK_READ,
                capability::TASK_CREATE,
                capability::TASK_DELETE,
                capability::TASK_RELEASE_ANY,
                capability::CHANGE_READ,
                capability::CODE_READ,
                capability::CHANGE_REVIEW,
                capability::TAG_WRITE,
                capability::AGENT_MANAGE,
                capability::ATTEMPT_WATCH,
                capability::ATTEMPT_STEER,
                capability::AGENT_STOP,
                capability::AGENT_READ_ANY,
                capability::AGENT_STOP_ANY,
                capability::TASK_REQUEUE,
                capability::CATALOG_MANAGE,
                capability::CATALOG_READ,
                capability::SECRET_MANAGE,
                capability::ENVIRONMENT_MANAGE,
                capability::ROLE_MANAGE,
            ]
        );
    }

    #[test]
    fn a_person_who_owns_an_agent_is_offered_watching_steering_and_sharing_it() {
        let owner = capabilities(
            &person(),
            &Grants::person(
                false,
                vec![Grant {
                    role: PredefinedRole::Owner.into(),
                    scope: GrantScope::Agent(AgentId(Uuid::new_v4())),
                    source: GrantSource::AgentOwner,
                }],
            ),
            true,
            true,
        );

        assert_eq!(
            owner,
            [
                capability::TASK_READ,
                capability::CHANGE_READ,
                capability::CODE_READ,
                capability::ATTEMPT_WATCH,
                capability::ATTEMPT_STEER,
                capability::AGENT_STOP,
                capability::CATALOG_READ,
                capability::ROLE_MANAGE,
            ]
        );
    }
}
