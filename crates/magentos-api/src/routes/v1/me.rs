//! `GET /v1/me` handler.

use axum::{Json, response::IntoResponse};
use magentos_contracts::{MeResponse, Principal, capability};

use crate::auth::Caller;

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
pub(crate) async fn handler(Caller(principal): Caller) -> impl IntoResponse {
    Json(MeResponse {
        principal,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities(&principal),
    })
}

fn capabilities(principal: &Principal) -> Vec<String> {
    CAPABILITIES
        .iter()
        .filter(|(_, operator, agent)| match principal {
            Principal::Operator { .. } => *operator,
            Principal::Agent(_) => *agent,
            Principal::Worker => false,
        })
        .map(|(name, _, _)| (*name).to_owned())
        .collect()
}
