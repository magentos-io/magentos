//! What an agent's duty lets it claim: the duty matrix, folded over the scopes
//! of the agent's project, plus the role tags that opt an agent into test and
//! review tasks.

use magentos_contracts::{
    AgentPrincipal, DEFAULT_DOCUMENT_NAME, DocumentKind, DocumentStatus, ScopeRef, TaskKind,
};
use magentos_domain::{
    limits::Limits,
    matrix::{Matrix, claimable_kinds},
    verification::{Role, role_offer_tag},
    versioning::{Layer, rules},
};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{StorageError, access::chain_in, versioned::head_in};

/// The duty matrix that applies at `scope`: the built-in one, the deployment's
/// document in its place, and each approved document below, narrowing.
pub(crate) async fn effective_matrix(
    connection: &mut PgConnection,
    scope: ScopeRef,
) -> Result<Matrix, StorageError> {
    let chain = chain_in(connection, scope).await?;
    let mut layers = Vec::new();
    for candidate in chain.0 {
        if let Some(head) = head_in(
            connection,
            DocumentKind::DutyMatrix,
            candidate,
            DEFAULT_DOCUMENT_NAME,
        )
        .await?
            && head.status == DocumentStatus::Approved
            && rules(DocumentKind::DutyMatrix)
                .validate(&head.document)
                .is_ok()
        {
            layers.push(Layer {
                scope: candidate.scope.as_str().to_owned(),
                document: head.document,
                enforced: head.enforced,
            });
        }
    }
    Ok(Matrix::effective(&layers))
}

/// The limits that apply at `scope`, and the revision of the narrowest
/// document among them (0 when none is set, and the built-in limits apply).
pub(crate) async fn effective_limits(
    connection: &mut PgConnection,
    scope: ScopeRef,
) -> Result<(Limits, i64), StorageError> {
    let chain = chain_in(connection, scope).await?;
    let mut layers = Vec::new();
    let mut revision = 0;
    for candidate in chain.0 {
        if let Some(head) = head_in(
            connection,
            DocumentKind::Limits,
            candidate,
            DEFAULT_DOCUMENT_NAME,
        )
        .await?
            && head.status == DocumentStatus::Approved
            && rules(DocumentKind::Limits).validate(&head.document).is_ok()
        {
            revision = head.revision;
            layers.push(Layer {
                scope: candidate.scope.as_str().to_owned(),
                document: head.document,
                enforced: head.enforced,
            });
        }
    }
    Ok((Limits::effective(&layers), revision))
}

/// The kinds of task `agent` may claim, by name.
pub(crate) async fn allowed_kinds(
    connection: &mut PgConnection,
    agent: AgentPrincipal,
) -> Result<Vec<String>, StorageError> {
    let duty: Option<String> = sqlx::query_scalar("SELECT duty FROM agents WHERE id = $1")
        .bind(agent.agent_id.0)
        .fetch_optional(&mut *connection)
        .await?;
    // An agent that is not registered cannot authenticate; tests and tools
    // that claim as one take the default duty.
    let duty = duty.unwrap_or_else(magentos_contracts::default_duty);
    let offers: Vec<String> =
        sqlx::query_scalar("SELECT key FROM resource_tags WHERE agent_id = $1 AND key = ANY($2)")
            .bind(agent.agent_id.0)
            .bind([role_offer_tag(Role::Test), role_offer_tag(Role::Review)])
            .fetch_all(&mut *connection)
            .await?;
    let matrix = effective_matrix(connection, ScopeRef::project(agent.project_id.0)).await?;
    Ok(claimable_kinds(
        &matrix,
        &duty,
        offers.contains(&role_offer_tag(Role::Test)),
        offers.contains(&role_offer_tag(Role::Review)),
    )
    .into_iter()
    .map(|kind: TaskKind| kind.as_str().to_owned())
    .collect())
}

/// Verifies that `agent`'s duty may claim the task `task_id`.
pub(crate) async fn ensure_kind_allowed(
    connection: &mut PgConnection,
    task_id: Uuid,
    agent: AgentPrincipal,
) -> Result<(), StorageError> {
    let kind: String = sqlx::query_scalar("SELECT kind FROM tasks WHERE id = $1")
        .bind(task_id)
        .fetch_one(&mut *connection)
        .await?;
    if allowed_kinds(connection, agent).await?.contains(&kind) {
        Ok(())
    } else {
        Err(StorageError::DutyCannotClaim(kind))
    }
}
