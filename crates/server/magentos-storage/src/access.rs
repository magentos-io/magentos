//! Access: grants, agents' requests, and the delegation setting, kept in
//! PostgreSQL. The decisions are `magentos_domain::access`'s; this module
//! loads what they decide against and stores what they return.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AccessRequest, AccessScope, AgentId, CapabilityRequest, DelegationSetting, Grant, GrantRequest,
    GrantSource, GrantSubject, Params, Principal, RequestAnswer, RequestStatus, ScopeChain,
    ScopeRef, TaskId, UserId, ValidationError, Decision,
};
use magentos_domain::access::{Access, Refusal, Registry};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
};

const GRANT_SCOPE: &str = "access.grant";
const REVOKE_SCOPE: &str = "access.revoke";
const REQUEST_SCOPE: &str = "access.request";
const ANSWER_SCOPE: &str = "access.answer";
const DELEGATION_SCOPE: &str = "access.delegation";

fn refused(refusal: Refusal) -> StorageError {
    match refusal {
        Refusal::Forbidden(text) | Refusal::Escalation(text) => StorageError::AccessForbidden(text),
        Refusal::Invalid(text) => {
            StorageError::InvalidRequest(ValidationError::InvalidAccess(text))
        }
        Refusal::Conflict(text) => StorageError::AccessConflict(text),
    }
}

/// What a decision is made against: the registry and the stored grants and
/// settings.
pub struct AccessSnapshot {
    registry: Registry,
    grants: Vec<Grant>,
    delegation: Vec<DelegationSetting>,
    now: DateTime<Utc>,
}

impl AccessSnapshot {
    /// The decisions of this snapshot.
    pub fn access(&self) -> Access<'_> {
        Access::new(&self.registry, &self.grants, &self.delegation, self.now)
    }

    /// The grants it holds.
    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }
}

impl Store {
    /// Who the deployment's modules are: shell and secrets are decided by the
    /// caller, because they depend on the deployment's configuration.
    fn registry(shell: bool, secrets: bool) -> Registry {
        Registry::built_in()
            .with_module(magentos_contracts::MODULE_SHELL, shell)
            .with_module(magentos_contracts::MODULE_SECRETS, secrets)
    }

    /// An agent as a principal: the project its token is confined to.
    pub async fn agent_principal(&self, agent: AgentId) -> Result<Principal, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let project = agent_project(&mut connection, agent).await?;
        Ok(Principal::Agent(magentos_contracts::AgentPrincipal {
            agent_id: agent,
            project_id: magentos_contracts::ProjectId(project),
        }))
    }

    /// The scopes from the deployment down to `scope`, widest first. The
    /// resource must exist.
    pub async fn scope_chain(&self, scope: ScopeRef) -> Result<ScopeChain, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await
    }

    /// A snapshot for deciding about `principal`: its own grants, and every
    /// delegation setting.
    pub async fn access_snapshot(
        &self,
        principal: &Principal,
        shell: bool,
        secrets: bool,
    ) -> Result<AccessSnapshot, StorageError> {
        let mut connection = self.pool.acquire().await?;
        snapshot_in(&mut connection, principal, Self::registry(shell, secrets)).await
    }

    /// May `principal` use `capability` at `scope` with the limits `wanted`?
    pub async fn decide_access(
        &self,
        principal: &Principal,
        capability: &str,
        wanted: &Params,
        scope: ScopeRef,
        shell: bool,
        secrets: bool,
    ) -> Result<Decision, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let chain = chain_in(&mut connection, scope).await?;
        let snapshot =
            snapshot_in(&mut connection, principal, Self::registry(shell, secrets)).await?;
        Ok(snapshot
            .access()
            .decide(principal, capability, wanted, &chain))
    }

    /// The capabilities `principal` holds somewhere, with its live grants.
    pub async fn capabilities_of(
        &self,
        principal: &Principal,
        shell: bool,
        secrets: bool,
    ) -> Result<Vec<String>, StorageError> {
        let snapshot = self.access_snapshot(principal, shell, secrets).await?;
        Ok(snapshot.access().capabilities_of(principal))
    }

    /// Grants a capability. `by` must hold what they grant, at least as
    /// widely, and `io.magentos.access.manage` where it applies.
    pub async fn grant_access(
        &self,
        by: &Principal,
        request: GrantRequest,
        idempotency_key: &str,
    ) -> Result<Grant, StorageError> {
        let hash = request_hash(GRANT_SCOPE, &request)?;
        let by = *by;
        self.run_command(
            GRANT_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let chain = chain_in(&mut **transaction, request.scope).await?;
                if let GrantSubject::Agent(agent) = request.subject {
                    let project = agent_project(&mut **transaction, agent).await?;
                    if !chain.covers(&ScopeRef::project(project)) {
                        return Err(StorageError::AccessForbidden(
                            "a grant to an agent applies inside its own project".into(),
                        ));
                    }
                }
                let snapshot = snapshot_in(
                    &mut **transaction,
                    &by,
                    Registry::built_in()
                        .with_module(magentos_contracts::MODULE_SHELL, true)
                        .with_module(magentos_contracts::MODULE_SECRETS, true),
                )
                .await?;
                let grant = snapshot
                    .access()
                    .grant(&by, &request, &chain, Uuid::new_v4())
                    .map_err(refused)?;
                insert_grant(&mut **transaction, &grant).await?;
                let event = NewEvent::new(
                    "access",
                    grant.id,
                    "io.magentos.access.grant_created.v1",
                    &Audited::new(user_of(&by), &grant),
                )?;
                Ok(Executed {
                    response: grant,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Revokes a grant, at once.
    pub async fn revoke_grant(
        &self,
        by: &Principal,
        grant_id: Uuid,
        idempotency_key: &str,
    ) -> Result<Grant, StorageError> {
        let hash = request_hash(REVOKE_SCOPE, &grant_id)?;
        let by = *by;
        self.run_command(
            REVOKE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row: Option<GrantRow> = sqlx::query_as(GRANT_SELECT_BY_ID)
                    .bind(grant_id)
                    .fetch_optional(&mut **transaction)
                    .await?;
                let grant = row.ok_or(StorageError::GrantNotFound)?.into_grant()?;
                let chain = chain_in(&mut **transaction, grant.scope).await?;
                let snapshot = snapshot_in(&mut **transaction, &by, Registry::built_in()).await?;
                snapshot
                    .access()
                    .may_revoke(&by, &grant, &chain)
                    .map_err(refused)?;
                sqlx::query(
                    "UPDATE access_grants SET revoked_at = now(), revoked_by = $2
                     WHERE id = $1 AND revoked_at IS NULL",
                )
                .bind(grant_id)
                .bind(by.actor_id())
                .execute(&mut **transaction)
                .await?;
                let event = NewEvent::new(
                    "access",
                    grant_id,
                    "io.magentos.access.grant_revoked.v1",
                    &Audited::new(user_of(&by), &grant),
                )?;
                Ok(Executed {
                    response: grant,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The live grants of one subject, or of everyone when none is named,
    /// newest first.
    pub async fn list_grants(
        &self,
        subject: Option<GrantSubject>,
    ) -> Result<Vec<Grant>, StorageError> {
        let rows: Vec<GrantRow> = sqlx::query_as(&format!(
            "{GRANT_SELECT} WHERE revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > now())
               AND ($1::text IS NULL OR (subject_kind = $1 AND subject_id = $2))
             ORDER BY granted_at DESC, id LIMIT 500"
        ))
        .bind(subject.map(|subject| subject.kind()))
        .bind(subject.map(|subject| subject.uuid()))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(GrantRow::into_grant).collect()
    }

    /// An agent's request for a capability it lacks.
    pub async fn request_access(
        &self,
        agent: &Principal,
        request: CapabilityRequest,
        idempotency_key: &str,
    ) -> Result<AccessRequest, StorageError> {
        let Principal::Agent(principal) = *agent else {
            return Err(StorageError::AccessForbidden(
                "only an agent asks for a capability".into(),
            ));
        };
        let hash = request_hash(REQUEST_SCOPE, &request)?;
        let agent = *agent;
        self.run_command(
            REQUEST_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let scope = request
                    .scope
                    .unwrap_or_else(|| ScopeRef::project(principal.project_id.0));
                let chain = chain_in(&mut **transaction, scope).await?;
                let snapshot = snapshot_in(
                    &mut **transaction,
                    &agent,
                    Registry::built_in().with_module(magentos_contracts::MODULE_SECRETS, true),
                )
                .await?;
                let pending: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM access_requests
                     WHERE agent_id = $1 AND status = 'pending'
                       AND requested_at > now() - make_interval(secs => $2)",
                )
                .bind(principal.agent_id.0)
                .bind(magentos_contracts::REQUEST_EXPIRY_SECONDS as f64)
                .fetch_one(&mut **transaction)
                .await?;
                let made = snapshot
                    .access()
                    .request(
                        &agent,
                        &request,
                        scope,
                        &chain,
                        usize::try_from(pending).unwrap_or(usize::MAX),
                        Uuid::new_v4(),
                    )
                    .map_err(refused)?;
                sqlx::query(
                    "INSERT INTO access_requests
                        (id, agent_id, capability, params, scope, scope_id, reason, task_id,
                         status, requested_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'pending', $9)",
                )
                .bind(made.id)
                .bind(made.agent_id.0)
                .bind(&made.capability)
                .bind(Json(&made.params))
                .bind(made.scope.scope.as_str())
                .bind(made.scope.id)
                .bind(&made.reason)
                .bind(made.task_id.map(|task| task.0))
                .bind(made.requested_at)
                .execute(&mut **transaction)
                .await?;
                let event = NewEvent::new(
                    "access",
                    made.id,
                    "io.magentos.access.request_created.v1",
                    &made,
                )?;
                Ok(Executed {
                    response: made,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// A person's answer to a request: approve, narrow, or deny.
    pub async fn answer_request(
        &self,
        by: &Principal,
        request_id: Uuid,
        answer: RequestAnswer,
        idempotency_key: &str,
    ) -> Result<AccessRequest, StorageError> {
        let hash = request_hash(ANSWER_SCOPE, &(request_id, &answer))?;
        let by = *by;
        self.run_command(
            ANSWER_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row: Option<RequestRow> = sqlx::query_as(&format!(
                    "{REQUEST_SELECT} WHERE id = $1 FOR UPDATE"
                ))
                .bind(request_id)
                .fetch_optional(&mut **transaction)
                .await?;
                let mut request = row.ok_or(StorageError::AccessRequestNotFound)?.into_request()?;
                let chain = chain_in(&mut **transaction, request.scope).await?;
                let snapshot = snapshot_in(
                    &mut **transaction,
                    &by,
                    Registry::built_in().with_module(magentos_contracts::MODULE_SECRETS, true),
                )
                .await?;
                let answered = snapshot
                    .access()
                    .answer(&by, &request, &answer, &chain, Uuid::new_v4())
                    .map_err(refused)?;
                if let Some(grant) = &answered.grant {
                    insert_grant(&mut **transaction, grant).await?;
                    request.grant_id = Some(grant.id);
                }
                request.status = answered.status;
                request.answered_by = match by {
                    Principal::User(user) => Some(user.user_id),
                    _ => None,
                };
                request.answered_at = Some(snapshot.now);
                sqlx::query(
                    "UPDATE access_requests
                     SET status = $2, answered_by = $3, answered_at = $4, grant_id = $5
                     WHERE id = $1",
                )
                .bind(request_id)
                .bind(request.status.as_str())
                .bind(request.answered_by.map(|user| user.0))
                .bind(request.answered_at)
                .bind(request.grant_id)
                .execute(&mut **transaction)
                .await?;
                let event = NewEvent::new(
                    "access",
                    request_id,
                    "io.magentos.access.request_answered.v1",
                    &Audited::new(user_of(&by), &request),
                )?;
                Ok(Executed {
                    response: request,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Requests, newest first, optionally only those with `status` or made by
    /// `agent`. Pending requests that waited too long are shown as expired.
    pub async fn list_requests(
        &self,
        status: Option<RequestStatus>,
        agent: Option<AgentId>,
    ) -> Result<Vec<AccessRequest>, StorageError> {
        let rows: Vec<RequestRow> = sqlx::query_as(&format!(
            "{REQUEST_SELECT}
             WHERE ($1::text IS NULL OR status = $1)
               AND ($2::uuid IS NULL OR agent_id = $2)
             ORDER BY requested_at DESC, id LIMIT 500"
        ))
        .bind(status.map(RequestStatus::as_str))
        .bind(agent.map(|agent| agent.0))
        .fetch_all(&self.pool)
        .await?;
        let now = Utc::now();
        rows.into_iter()
            .map(|row| {
                let mut request = row.into_request()?;
                if request.status == RequestStatus::Pending
                    && request.requested_at
                        + chrono::Duration::seconds(magentos_contracts::REQUEST_EXPIRY_SECONDS)
                        <= now
                {
                    request.status = RequestStatus::Expired;
                }
                Ok(request)
            })
            .collect()
    }

    /// One request.
    pub async fn get_request(&self, id: Uuid) -> Result<AccessRequest, StorageError> {
        let row: Option<RequestRow> =
            sqlx::query_as(&format!("{REQUEST_SELECT} WHERE id = $1"))
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        row.ok_or(StorageError::AccessRequestNotFound)?.into_request()
    }

    /// Switches agent requests on or off at a scope. A narrower scope can only
    /// switch off what a wider one switched on, which the decision enforces.
    pub async fn set_delegation(
        &self,
        by: &Principal,
        setting: DelegationSetting,
        idempotency_key: &str,
    ) -> Result<DelegationSetting, StorageError> {
        let hash = request_hash(DELEGATION_SCOPE, &setting)?;
        let by = *by;
        self.run_command(
            DELEGATION_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let chain = chain_in(&mut **transaction, setting.scope).await?;
                let snapshot = snapshot_in(&mut **transaction, &by, Registry::built_in()).await?;
                if !snapshot
                    .access()
                    .decide(
                        &by,
                        magentos_contracts::access_capability::DELEGATION_MANAGE,
                        &Params::none(),
                        &chain,
                    )
                    .allowed
                {
                    return Err(StorageError::AccessForbidden(
                        "switching requests needs io.magentos.delegation.manage here".into(),
                    ));
                }
                sqlx::query(
                    "INSERT INTO delegation_settings (scope, scope_id, enabled, changed_by)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT (scope, COALESCE(scope_id, '00000000-0000-0000-0000-000000000000'::uuid))
                     DO UPDATE SET enabled = EXCLUDED.enabled, changed_by = EXCLUDED.changed_by,
                                   changed_at = now()",
                )
                .bind(setting.scope.scope.as_str())
                .bind(setting.scope.id)
                .bind(setting.enabled)
                .bind(by.actor_id())
                .execute(&mut **transaction)
                .await?;
                let event = NewEvent::new(
                    "access",
                    setting.scope.id.unwrap_or(Uuid::nil()),
                    "io.magentos.access.delegation_changed.v1",
                    &Audited::new(user_of(&by), &setting),
                )?;
                Ok(Executed {
                    response: setting,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The delegation settings that apply at `scope`, widest first, and
    /// whether agents may ask there.
    pub async fn delegation_at(
        &self,
        scope: ScopeRef,
    ) -> Result<(Vec<DelegationSetting>, bool), StorageError> {
        let mut connection = self.pool.acquire().await?;
        let chain = chain_in(&mut connection, scope).await?;
        let settings = load_delegation(&mut connection).await?;
        let applying: Vec<DelegationSetting> = chain
            .0
            .iter()
            .filter_map(|scope| settings.iter().find(|setting| setting.scope == *scope))
            .copied()
            .collect();
        let registry = Registry::built_in();
        let enabled = Access::new(&registry, &[], &settings, Utc::now()).delegation_enabled(&chain);
        Ok((applying, enabled))
    }
}

fn user_of(principal: &Principal) -> Option<UserId> {
    match principal {
        Principal::User(user) => Some(user.user_id),
        _ => None,
    }
}

async fn agent_project(connection: &mut PgConnection, agent: AgentId) -> Result<Uuid, StorageError> {
    sqlx::query_scalar("SELECT project_id FROM agents WHERE id = $1")
        .bind(agent.0)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(StorageError::AgentNotFound)
}

/// The scopes from the deployment down to `scope`.
pub(crate) async fn chain_in(
    connection: &mut PgConnection,
    scope: ScopeRef,
) -> Result<ScopeChain, StorageError> {
    if !scope.is_well_formed() {
        return Err(StorageError::InvalidRequest(ValidationError::InvalidAccess(
            "the scope is malformed".into(),
        )));
    }
    let mut scopes = vec![ScopeRef::DEPLOYMENT];
    match (scope.scope, scope.id) {
        (AccessScope::Organization, Some(id)) => {
            let found: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM organizations WHERE id = $1)")
                    .bind(id)
                    .fetch_one(&mut *connection)
                    .await?;
            if !found {
                return Err(StorageError::OrganizationNotFound);
            }
            scopes.push(ScopeRef::organization(id));
        }
        (AccessScope::Project, Some(id)) => {
            let organization: Option<Option<Uuid>> =
                sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *connection)
                    .await?;
            let organization = organization.ok_or(StorageError::ProjectNotFound)?;
            scopes.extend(organization.map(ScopeRef::organization));
            scopes.push(ScopeRef::project(id));
        }
        (AccessScope::Repository, Some(id)) => {
            let row: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
                "SELECT r.project_id, p.organization_id
                 FROM repositories r JOIN projects p ON p.id = r.project_id
                 WHERE r.id = $1",
            )
            .bind(id)
            .fetch_optional(&mut *connection)
            .await?;
            let (project, organization) = row.ok_or(StorageError::RepositoryNotFound)?;
            scopes.extend(organization.map(ScopeRef::organization));
            scopes.push(ScopeRef::project(project));
            scopes.push(ScopeRef::repository(id));
        }
        _ => {}
    }
    Ok(ScopeChain(scopes))
}

pub(crate) async fn snapshot_in(
    connection: &mut PgConnection,
    principal: &Principal,
    registry: Registry,
) -> Result<AccessSnapshot, StorageError> {
    let subject = match principal {
        Principal::User(user) => Some(GrantSubject::User(user.user_id)),
        Principal::Agent(agent) => Some(GrantSubject::Agent(agent.agent_id)),
        Principal::Operator | Principal::Worker => None,
    };
    let rows: Vec<GrantRow> = match subject {
        Some(subject) => {
            sqlx::query_as(&format!(
                "{GRANT_SELECT} WHERE revoked_at IS NULL
                   AND (expires_at IS NULL OR expires_at > now())
                   AND subject_kind = $1 AND subject_id = $2"
            ))
            .bind(subject.kind())
            .bind(subject.uuid())
            .fetch_all(&mut *connection)
            .await?
        }
        None => Vec::new(),
    };
    let grants = rows
        .into_iter()
        .map(GrantRow::into_grant)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AccessSnapshot {
        registry,
        grants,
        delegation: load_delegation(connection).await?,
        now: Utc::now(),
    })
}

async fn load_delegation(
    connection: &mut PgConnection,
) -> Result<Vec<DelegationSetting>, StorageError> {
    let rows: Vec<(String, Option<Uuid>, bool)> =
        sqlx::query_as("SELECT scope, scope_id, enabled FROM delegation_settings")
            .fetch_all(&mut *connection)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(scope, id, enabled)| {
            Some(DelegationSetting {
                scope: ScopeRef {
                    scope: AccessScope::parse(&scope)?,
                    id,
                },
                enabled,
            })
        })
        .collect())
}

async fn insert_grant(connection: &mut PgConnection, grant: &Grant) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO access_grants
            (id, subject_kind, subject_id, capability, params, scope, scope_id, expires_at,
             granted_by, request_id, granted_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(grant.id)
    .bind(grant.subject.kind())
    .bind(grant.subject.uuid())
    .bind(&grant.capability)
    .bind(Json(&grant.params))
    .bind(grant.scope.scope.as_str())
    .bind(grant.scope.id)
    .bind(grant.expires_at)
    .bind(grant.granted_by.map(|user| user.0))
    .bind(match grant.source {
        GrantSource::Manual => None,
        GrantSource::Request(id) => Some(id),
    })
    .bind(grant.granted_at)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

const GRANT_SELECT: &str = "SELECT id, subject_kind, subject_id, capability, params, scope,
        scope_id, expires_at, granted_by, request_id, granted_at FROM access_grants";
const GRANT_SELECT_BY_ID: &str = "SELECT id, subject_kind, subject_id, capability, params, scope,
        scope_id, expires_at, granted_by, request_id, granted_at FROM access_grants
        WHERE id = $1 AND revoked_at IS NULL";

#[derive(sqlx::FromRow)]
struct GrantRow {
    id: Uuid,
    subject_kind: String,
    subject_id: Uuid,
    capability: String,
    params: Json<Params>,
    scope: String,
    scope_id: Option<Uuid>,
    expires_at: Option<DateTime<Utc>>,
    granted_by: Option<Uuid>,
    request_id: Option<Uuid>,
    granted_at: DateTime<Utc>,
}

impl GrantRow {
    fn into_grant(self) -> Result<Grant, StorageError> {
        let subject = match self.subject_kind.as_str() {
            "user" => GrantSubject::User(UserId(self.subject_id)),
            "agent" => GrantSubject::Agent(AgentId(self.subject_id)),
            _ => return Err(StorageError::InvalidStoredAccess),
        };
        Ok(Grant {
            id: self.id,
            subject,
            capability: self.capability,
            params: self.params.0,
            scope: ScopeRef {
                scope: AccessScope::parse(&self.scope).ok_or(StorageError::InvalidStoredAccess)?,
                id: self.scope_id,
            },
            expires_at: self.expires_at,
            granted_by: self.granted_by.map(UserId),
            source: self.request_id.map_or(GrantSource::Manual, GrantSource::Request),
            granted_at: self.granted_at,
        })
    }
}

const REQUEST_SELECT: &str = "SELECT id, agent_id, capability, params, scope, scope_id, reason,
        task_id, status, requested_at, answered_by, answered_at, grant_id FROM access_requests";

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    agent_id: Uuid,
    capability: String,
    params: Json<Params>,
    scope: String,
    scope_id: Option<Uuid>,
    reason: String,
    task_id: Option<Uuid>,
    status: String,
    requested_at: DateTime<Utc>,
    answered_by: Option<Uuid>,
    answered_at: Option<DateTime<Utc>>,
    grant_id: Option<Uuid>,
}

impl RequestRow {
    fn into_request(self) -> Result<AccessRequest, StorageError> {
        Ok(AccessRequest {
            id: self.id,
            agent_id: AgentId(self.agent_id),
            capability: self.capability,
            params: self.params.0,
            scope: ScopeRef {
                scope: AccessScope::parse(&self.scope).ok_or(StorageError::InvalidStoredAccess)?,
                id: self.scope_id,
            },
            reason: self.reason,
            task_id: self.task_id.map(TaskId),
            status: RequestStatus::parse(&self.status).ok_or(StorageError::InvalidStoredAccess)?,
            requested_at: self.requested_at,
            answered_by: self.answered_by.map(UserId),
            answered_at: self.answered_at,
            grant_id: self.grant_id,
        })
    }
}
