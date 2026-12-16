//! `GET /v1/me` handler.

use axum::{Json, extract::State, response::IntoResponse};
use magentos_contracts::{MODULE_SECRETS, MODULE_SHELL, MeResponse, Principal};
use magentos_domain::access::{Access, Registry};

use crate::{auth::Caller, state::AppState};

/// Describes the caller, so a client can adapt to what it may do.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Caller(principal): Caller,
) -> impl IntoResponse {
    Json(MeResponse {
        principal,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities(&principal, state.shell_enabled, state.secrets.is_some()),
    })
}

/// The capabilities the caller holds, from the registry. The web shell is the
/// operator's and administrators', and only when the deployment offers it:
/// agents are untrusted and never get a shell. Secrets are offered only when
/// the deployment has a secret store: their management to the operator and
/// administrators, their values to agents.
fn capabilities(principal: &Principal, shell_enabled: bool, secrets_enabled: bool) -> Vec<String> {
    let registry = Registry::built_in()
        .with_module(MODULE_SHELL, shell_enabled)
        .with_module(MODULE_SECRETS, secrets_enabled);
    Access::defaults_only(&registry).capabilities_of(principal)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{AgentId, AgentPrincipal, Principal, ProjectId, capability};
    use uuid::Uuid;

    use super::capabilities;

    #[test]
    fn offers_the_shell_to_operators_only_when_enabled() {
        let operator = Principal::Operator;
        let agent = Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(Uuid::new_v4()),
        });
        let has_shell = |principal, enabled| {
            capabilities(&principal, enabled, false)
                .iter()
                .any(|name| name == capability::SHELL_USE)
        };

        assert!(has_shell(operator, true));
        assert!(!has_shell(operator, false));
        assert!(!has_shell(agent, true));
        assert!(!has_shell(Principal::Worker, true));
    }

    #[test]
    fn offers_secrets_only_with_a_secret_store() {
        let agent = Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(Uuid::new_v4()),
        });
        let has = |principal, enabled, name: &str| {
            capabilities(&principal, false, enabled)
                .iter()
                .any(|capability| capability == name)
        };

        assert!(has(Principal::Operator, true, capability::SECRET_MANAGE));
        assert!(!has(Principal::Operator, true, capability::TASK_SECRETS));
        assert!(!has(Principal::Operator, false, capability::SECRET_MANAGE));
        assert!(has(agent, true, capability::TASK_SECRETS));
        assert!(!has(agent, true, capability::SECRET_MANAGE));
        assert!(!has(agent, false, capability::TASK_SECRETS));
        assert!(!has(Principal::Worker, true, capability::SECRET_MANAGE));
    }
}
