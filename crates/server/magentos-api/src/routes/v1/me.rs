//! `GET /v1/me` handler.

use axum::{Json, extract::State, response::IntoResponse};
use magentos_contracts::{MeResponse, Principal, capability};

use crate::{auth::Caller, state::AppState};

/// Each capability and whether the operator (or an administrator), an agent,
/// and a member have it. It mirrors the route policy and the handlers' own
/// checks.
const CAPABILITIES: [(&str, bool, bool, bool); 19] = [
    (capability::TASK_READ, true, true, true),
    (capability::TASK_CREATE, true, false, false),
    (capability::TASK_DELETE, true, false, false),
    (capability::TASK_LEASE, false, true, false),
    (capability::TASK_RELEASE_OWN, false, true, false),
    (capability::TASK_RELEASE_ANY, true, false, false),
    (capability::CHANGE_READ, true, true, true),
    (capability::CODE_READ, true, false, true),
    (capability::CHANGE_PROPOSE, false, true, false),
    (capability::CHANGE_REVIEW, true, false, false),
    (capability::TAG_WRITE, true, false, false),
    (capability::AGENT_MANAGE, true, false, false),
    (capability::LOG_READ, true, false, false),
    (capability::ATTEMPT_WATCH, true, false, true),
    (capability::ATTEMPT_STEER, true, false, true),
    (capability::EVENTS_EXPORT, true, false, false),
    (capability::TASK_REQUEUE, true, false, false),
    (capability::DELIVERY_MANAGE, true, false, false),
    (capability::CATALOG_MANAGE, true, false, false),
];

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

/// The web shell is the operator's and administrators', and only when the
/// deployment offers it: agents are untrusted and never get a shell. Secrets
/// are offered only when the deployment has a secret store: their management
/// to the operator and administrators, their values to agents.
fn capabilities(principal: &Principal, shell_enabled: bool, secrets_enabled: bool) -> Vec<String> {
    let shell = (shell_enabled && principal.administers()).then_some(capability::SHELL_USE);
    let secrets = secrets_enabled
        .then(|| match principal {
            Principal::Agent(_) => Some(capability::TASK_SECRETS),
            _ if principal.administers() => Some(capability::SECRET_MANAGE),
            _ => None,
        })
        .flatten();
    CAPABILITIES
        .iter()
        .filter(|(_, operator, agent, member)| match principal {
            Principal::Agent(_) => *agent,
            Principal::Worker => false,
            Principal::User(user) if !user.admin => *member,
            Principal::Operator | Principal::User(_) => *operator,
        })
        .map(|(name, _, _, _)| *name)
        .chain(shell)
        .chain(secrets)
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
