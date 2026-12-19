//! The scope chain: where a resource sits in the hierarchy of tenant,
//! organisation, project, repository, agent, and user. Every feature that
//! folds layers or checks where something applies asks here, so the
//! hierarchy is looked up in one place.

use magentos_contracts::{Scope, ScopeChain, ScopeRef, ValidationError};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::StorageError;

/// The tenant of `tenant`, which must exist.
async fn tenant_in(connection: &mut PgConnection, tenant: Uuid) -> Result<ScopeRef, StorageError> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tenants WHERE id = $1)")
        .bind(tenant)
        .fetch_one(&mut *connection)
        .await?;
    if !found {
        return Err(StorageError::TenantNotFound);
    }
    Ok(ScopeRef::from_key(Scope::Tenant, tenant))
}

/// The scopes from the tenant down to `scope`, each checked to exist. An
/// agent has no repository, so its chain skips that level; a user's own
/// layer hangs off the tenant.
pub(crate) async fn chain_in(
    connection: &mut PgConnection,
    scope: ScopeRef,
) -> Result<ScopeChain, StorageError> {
    if !scope.is_well_formed() {
        return Err(StorageError::InvalidRequest(
            ValidationError::InvalidAccess("the scope is malformed".into()),
        ));
    }
    let id = scope.key();
    let mut scopes = Vec::new();
    match scope.scope {
        Scope::Tenant => scopes.push(tenant_in(connection, id).await?),
        Scope::Organization => {
            let tenant: Uuid =
                sqlx::query_scalar("SELECT tenant_id FROM organizations WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *connection)
                    .await?
                    .ok_or(StorageError::OrganizationNotFound)?;
            scopes.push(ScopeRef::from_key(Scope::Tenant, tenant));
            scopes.push(ScopeRef::organization(id));
        }
        Scope::Project => {
            scopes.extend(project_chain(connection, id).await?);
        }
        Scope::Repository => {
            let project: Uuid =
                sqlx::query_scalar("SELECT project_id FROM repositories WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *connection)
                    .await?
                    .ok_or(StorageError::RepositoryNotFound)?;
            scopes.extend(project_chain(connection, project).await?);
            scopes.push(ScopeRef::repository(id));
        }
        Scope::Agent => {
            let project: Uuid = sqlx::query_scalar("SELECT project_id FROM agents WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *connection)
                .await?
                .ok_or(StorageError::AgentNotFound)?;
            scopes.extend(project_chain(connection, project).await?);
            scopes.push(ScopeRef::agent(id));
        }
        Scope::User => {
            let tenant: Uuid = sqlx::query_scalar("SELECT tenant_id FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *connection)
                .await?
                .ok_or(StorageError::UserNotFound)?;
            scopes.push(ScopeRef::from_key(Scope::Tenant, tenant));
            scopes.push(ScopeRef::user(id));
        }
    }
    Ok(ScopeChain(scopes))
}

/// The tenant, the organisation when the project has one, and the project.
/// A project a user owns belongs to the owner's tenant and has no
/// organisation.
async fn project_chain(
    connection: &mut PgConnection,
    project: Uuid,
) -> Result<Vec<ScopeRef>, StorageError> {
    let row: Option<(Option<Uuid>, Uuid)> = sqlx::query_as(
        "SELECT p.organization_id, COALESCE(o.tenant_id, u.tenant_id)
         FROM projects p
         LEFT JOIN organizations o ON o.id = p.organization_id
         LEFT JOIN users u ON u.id = p.user_id
         WHERE p.id = $1",
    )
    .bind(project)
    .fetch_optional(&mut *connection)
    .await?;
    let (organization, tenant) = row.ok_or(StorageError::ProjectNotFound)?;
    let mut scopes = vec![ScopeRef::from_key(Scope::Tenant, tenant)];
    scopes.extend(organization.map(ScopeRef::organization));
    scopes.push(ScopeRef::project(project));
    Ok(scopes)
}

/// Refuses a scope the feature does not allow, such as a guardrail set on a
/// user.
pub(crate) fn ensure_allowed(scope: Scope, allowed: &[Scope]) -> Result<(), StorageError> {
    if allowed.contains(&scope) {
        return Ok(());
    }
    Err(StorageError::InvalidRequest(
        ValidationError::InvalidAccess(format!("`{scope}` is not a scope of this setting")),
    ))
}

/// The scopes of `target`'s chain that the feature allows, widest first, each
/// checked to exist: the layers the feature folds.
pub(crate) async fn layers_in(
    connection: &mut PgConnection,
    target: ScopeRef,
    allowed: &[Scope],
) -> Result<Vec<ScopeRef>, StorageError> {
    ensure_allowed(target.scope, allowed)?;
    Ok(chain_in(connection, target)
        .await?
        .layers(allowed)
        .collect())
}
