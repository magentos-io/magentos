//! `GET /v1/me` handler.

use axum::{Json, extract::State, response::IntoResponse};
use magentos_contracts::{MeResponse, Principal, capability};

use crate::{auth::Caller, state::AppState};

/// Each capability and whether the operator and an agent have it. It mirrors
/// the route policy and the handlers' own checks.
const CAPABILITIES: [(&str, bool, bool); 16] = [
    (capability::TASK_READ, true, true),
    (capability::TASK_CREATE, true, false),
    (capability::TASK_DELETE, true, false),
    (capability::TASK_LEASE, false, true),
    (capability::TASK_RELEASE_OWN, false, true),
    (capability::TASK_RELEASE_ANY, true, false),
    (capability::CHANGE_READ, true, true),
    (capability::CODE_READ, true, false),
    (capability::CHANGE_PROPOSE, false, true),
    (capability::CHANGE_REVIEW, true, false),
    (capability::TAG_WRITE, true, false),
    (capability::AGENT_MANAGE, true, false),
    (capability::LOG_READ, true, false),
    (capability::TASK_REQUEUE, true, false),
    (capability::DELIVERY_MANAGE, true, false),
    (capability::CATALOG_MANAGE, true, false),
];

/// Describes the caller, so a client can adapt to what it may do.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Caller(principal): Caller,
) -> impl IntoResponse {
    Json(MeResponse {
        principal,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities(&principal, state.shell_enabled),
    })
}

/// The web shell is the operator's, and only when the deployment offers it:
/// agents are untrusted and never get a shell.
fn capabilities(principal: &Principal, shell_enabled: bool) -> Vec<String> {
    let shell = (shell_enabled && matches!(principal, Principal::Operator { .. }))
        .then_some(capability::SHELL_USE);
    CAPABILITIES
        .iter()
        .filter(|(_, operator, agent)| match principal {
            Principal::Operator { .. } => *operator,
            Principal::Agent(_) => *agent,
            Principal::Worker => false,
        })
        .map(|(name, _, _)| *name)
        .chain(shell)
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{AgentId, AgentPrincipal, Principal, ProjectId, capability};
    use uuid::Uuid;

    use super::capabilities;

    #[test]
    fn offers_the_shell_to_operators_only_when_enabled() {
        let operator = Principal::Operator { label: None };
        let agent = Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(Uuid::new_v4()),
        });
        let has_shell = |principal, enabled| {
            capabilities(&principal, enabled)
                .iter()
                .any(|name| name == capability::SHELL_USE)
        };

        assert!(has_shell(operator, true));
        assert!(!has_shell(operator, false));
        assert!(!has_shell(agent, true));
        assert!(!has_shell(Principal::Worker, true));
    }
}
