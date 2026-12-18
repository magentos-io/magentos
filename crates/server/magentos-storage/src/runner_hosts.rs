//! Runner hosts: the machines agents run on, which share their capacity.
//!
//! An agent registers its host with its own token; the host belongs to the
//! owner of the agent's project, and only agents under the same owner may
//! register it again.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, AgentPrincipal, OrganizationId, ProjectId, RUNNER_HOST_AVAILABILITY_REPORTED,
    RegisterRunnerHostRequest, ReportAvailabilityRequest, ReportedSlot, RunnerHostAvailability,
    RunnerHostAvailabilityReported, RunnerHostId, RunnerHostOwner, RunnerHostResponse, RunnerOffer,
    UserId, validate_register_runner_host, validate_report_availability,
};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Executed, NewEvent, request_hash},
};

const RUNNER_HOST_REGISTER_SCOPE: &str = "runner_hosts.register";
const RUNNER_HOST_AVAILABILITY_SCOPE: &str = "runner_hosts.report_availability";
const RUNNER_HOST_TRUST_SCOPE: &str = "runner_hosts.trust";
const RUNNER_HOST_COLUMNS: &str = "id, organization_id, user_id, project_id, name, hardware, \
                                   capacity, software, offer, registered_at, reported_at, \
                                   public_key, trusted_at";

/// What `io.magentos.runner_host.registered.v1` carries: the host, and the
/// agent that registered it.
#[derive(Serialize)]
struct Registered<'a> {
    agent_id: AgentId,
    #[serde(flatten)]
    host: &'a RunnerHostResponse,
}

impl Store {
    /// Registers runner host `host_id` as `agent` reports it, and links the
    /// agent to it. Refused with [`StorageError::RunnerHostOwnedElsewhere`]
    /// when the host belongs to another owner than the agent's project.
    pub async fn register_runner_host(
        &self,
        agent: AgentPrincipal,
        host_id: RunnerHostId,
        request: RegisterRunnerHostRequest,
        idempotency_key: &str,
    ) -> Result<RunnerHostResponse, StorageError> {
        validate_register_runner_host(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(
            RUNNER_HOST_REGISTER_SCOPE,
            &(agent.agent_id, host_id, &request),
        )?;
        self.run_command(
            RUNNER_HOST_REGISTER_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let owner = project_host_owner(transaction, agent.project_id).await?;
                let existing = sqlx::query_as::<_, OwnerRow>(
                    "SELECT organization_id, user_id, project_id FROM runner_hosts
                     WHERE id = $1 FOR UPDATE",
                )
                .bind(host_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                if existing.is_some_and(|row| row.owner() != Some(owner.clone())) {
                    return Err(StorageError::RunnerHostOwnedElsewhere);
                }
                let public_key = request
                    .public_key
                    .as_deref()
                    .and_then(magentos_contracts::parse_recipient);
                // The first key a host registers is kept: a stolen token
                // cannot swap in a key of its own.
                let known: Option<Vec<u8>> =
                    sqlx::query_scalar("SELECT public_key FROM runner_hosts WHERE id = $1")
                        .bind(host_id.0)
                        .fetch_optional(&mut **transaction)
                        .await?
                        .flatten();
                if let (Some(known), Some(offered)) = (&known, &public_key)
                    && known.as_slice() != offered.as_slice()
                {
                    return Err(StorageError::RunnerHostKeyChanged);
                }
                let (organization_id, user_id, project_id) = match &owner {
                    RunnerHostOwner::Organization(id) => (Some(id.0), None, None),
                    RunnerHostOwner::User(id) => (None, Some(id.0), None),
                    RunnerHostOwner::Project(id) => (None, None, Some(id.0)),
                };
                sqlx::query(
                    "INSERT INTO runner_hosts (id, organization_id, user_id, project_id, name,
                                               hardware, capacity, software, offer, public_key)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                     ON CONFLICT (id) DO UPDATE SET
                         name = EXCLUDED.name,
                         hardware = EXCLUDED.hardware,
                         capacity = EXCLUDED.capacity,
                         software = EXCLUDED.software,
                         offer = EXCLUDED.offer,
                         public_key = COALESCE(runner_hosts.public_key, EXCLUDED.public_key),
                         reported_at = now()",
                )
                .bind(host_id.0)
                .bind(organization_id)
                .bind(user_id)
                .bind(project_id)
                .bind(request.name.trim())
                .bind(Json(&request.hardware))
                .bind(Json(&request.capacity))
                .bind(Json(&request.software))
                .bind(Json(&request.offer))
                .bind(public_key.as_ref().map(<[u8; 32]>::as_slice))
                .execute(&mut **transaction)
                .await?;
                sqlx::query(
                    "UPDATE agents SET host_id = $1
                     WHERE id = $2 AND host_id IS DISTINCT FROM $1",
                )
                .bind(host_id.0)
                .bind(agent.agent_id.0)
                .execute(&mut **transaction)
                .await?;
                let response = load(transaction, host_id)
                    .await?
                    .ok_or(StorageError::RunnerHostNotFound)?;
                let event = NewEvent::new(
                    "runner_host",
                    host_id.0,
                    "io.magentos.runner_host.registered.v1",
                    &Registered {
                        agent_id: agent.agent_id,
                        host: &response,
                    },
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Trusts a host, or stops: only a trusted host's signature lets the
    /// server seal secrets to a key its runner made (ADR 0019). A host with no
    /// key cannot be trusted.
    pub async fn trust_runner_host(
        &self,
        host_id: RunnerHostId,
        trusted: bool,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RunnerHostResponse, StorageError> {
        let hash = request_hash(RUNNER_HOST_TRUST_SCOPE, &(host_id, trusted))?;
        self.run_command(
            RUNNER_HOST_TRUST_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let key: Option<Option<Vec<u8>>> = sqlx::query_scalar(
                    "SELECT public_key FROM runner_hosts WHERE id = $1 FOR UPDATE",
                )
                .bind(host_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                match key {
                    None => return Err(StorageError::RunnerHostNotFound),
                    Some(None) if trusted => return Err(StorageError::RunnerHostHasNoKey),
                    Some(_) => {}
                }
                sqlx::query(
                    "UPDATE runner_hosts
                     SET trusted_at = CASE WHEN $2 THEN now() ELSE NULL END,
                         trusted_by = CASE WHEN $2 THEN $3::uuid ELSE NULL END
                     WHERE id = $1",
                )
                .bind(host_id.0)
                .bind(trusted)
                .bind(actor.map(|user| user.0))
                .execute(&mut **transaction)
                .await?;
                let response = load(transaction, host_id)
                    .await?
                    .ok_or(StorageError::RunnerHostNotFound)?;
                let event = NewEvent::new(
                    "runner_host",
                    host_id.0,
                    if trusted {
                        "io.magentos.runner_host.trusted.v1"
                    } else {
                        "io.magentos.runner_host.untrusted.v1"
                    },
                    &crate::command::Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The identity key of the host an agent runs on, and whether an
    /// operator trusts it; `None` when the agent has no host or the host no key.
    pub async fn agent_host_key(
        &self,
        agent_id: AgentId,
    ) -> Result<Option<([u8; 32], bool)>, StorageError> {
        let row: Option<(Option<Vec<u8>>, bool)> = sqlx::query_as(
            "SELECT host.public_key, host.trusted_at IS NOT NULL
             FROM agents agent JOIN runner_hosts host ON host.id = agent.host_id
             WHERE agent.id = $1",
        )
        .bind(agent_id.0)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.and_then(|(key, trusted)| {
            key.and_then(|key| <[u8; 32]>::try_from(key).ok())
                .map(|key| (key, trusted))
        }))
    }

    /// Records what host `host_id`'s slots are doing, as `agent`, one of its
    /// agents, reports it. Emits
    /// `io.magentos.runner_host.availability_reported.v1` only when the report
    /// differs from the last one; the time of the report moves either way.
    pub async fn report_runner_host_availability(
        &self,
        agent: AgentPrincipal,
        host_id: RunnerHostId,
        request: ReportAvailabilityRequest,
        idempotency_key: &str,
    ) -> Result<RunnerHostAvailability, StorageError> {
        validate_report_availability(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(
            RUNNER_HOST_AVAILABILITY_SCOPE,
            &(agent.agent_id, host_id, &request),
        )?;
        self.run_command(
            RUNNER_HOST_AVAILABILITY_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let host_agents: Vec<(Uuid, Uuid)> = sqlx::query_as(
                    "SELECT agent.id, agent.project_id FROM runner_hosts host
                     JOIN agents agent ON agent.host_id = host.id
                     WHERE host.id = $1 FOR SHARE OF host",
                )
                .bind(host_id.0)
                .fetch_all(&mut **transaction)
                .await?;
                let project_of = |agent: AgentId| {
                    host_agents
                        .iter()
                        .find(|(id, _)| *id == agent.0)
                        .map(|(_, project)| ProjectId(*project))
                };
                let on_host = |agent: AgentId| project_of(agent).is_some();
                if !on_host(agent.agent_id)
                    || request.slots.iter().any(|slot| !on_host(slot.agent_id))
                {
                    return Err(StorageError::NotOnRunnerHost);
                }
                let previous: Option<Json<ReportAvailabilityRequest>> = sqlx::query_scalar(
                    "SELECT report FROM runner_host_availability WHERE host_id = $1 FOR UPDATE",
                )
                .bind(host_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                let reported_at: DateTime<Utc> = sqlx::query_scalar(
                    "INSERT INTO runner_host_availability (host_id, report) VALUES ($1, $2)
                     ON CONFLICT (host_id) DO UPDATE
                         SET report = EXCLUDED.report, reported_at = now()
                     RETURNING reported_at",
                )
                .bind(host_id.0)
                .bind(Json(&request))
                .fetch_one(&mut **transaction)
                .await?;
                let changed = previous.is_none_or(|Json(previous)| previous != request);
                let response = RunnerHostAvailability {
                    report: request.clone(),
                    reported_at,
                };
                let events = if changed {
                    let slots = request
                        .slots
                        .iter()
                        .filter_map(|slot| {
                            Some(ReportedSlot {
                                agent_id: slot.agent_id,
                                project_id: project_of(slot.agent_id)?,
                                task_id: slot.task_id,
                                busy_until: slot.busy_until,
                            })
                        })
                        .collect();
                    vec![NewEvent::new(
                        "runner_host",
                        host_id.0,
                        RUNNER_HOST_AVAILABILITY_REPORTED,
                        &RunnerHostAvailabilityReported {
                            host_id,
                            agent_id: agent.agent_id,
                            reported_at,
                            slots,
                            free_capacity: request.free_capacity.clone(),
                            warm_repositories: request.warm_repositories.clone(),
                        },
                    )?]
                } else {
                    Vec::new()
                };
                Ok(Executed { response, events })
            },
        )
        .await
    }

    /// Every runner host, most recently reported first.
    pub async fn list_runner_hosts(&self) -> Result<Vec<RunnerHostResponse>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let rows = sqlx::query_as::<_, HostRow>(&format!(
            "SELECT {RUNNER_HOST_COLUMNS} FROM runner_hosts ORDER BY reported_at DESC, id"
        ))
        .fetch_all(&mut *transaction)
        .await?;
        let mut hosts = Vec::with_capacity(rows.len());
        for row in rows {
            let id = row.id;
            let agents = host_agents(&mut transaction, id).await?;
            let mut host = row.into_response(agents)?;
            host.availability = availability(&mut transaction, id).await?;
            hosts.push(host);
        }
        transaction.commit().await?;
        Ok(hosts)
    }

    /// One runner host.
    pub async fn get_runner_host(
        &self,
        host_id: RunnerHostId,
    ) -> Result<RunnerHostResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        let host = load(&mut transaction, host_id)
            .await?
            .ok_or(StorageError::RunnerHostNotFound)?;
        transaction.commit().await?;
        Ok(host)
    }
}

/// Who a host registered by an agent of `project_id` belongs to.
async fn project_host_owner(
    connection: &mut PgConnection,
    project_id: ProjectId,
) -> Result<RunnerHostOwner, StorageError> {
    let row: Option<(Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT organization_id, user_id FROM projects WHERE id = $1")
            .bind(project_id.0)
            .fetch_optional(&mut *connection)
            .await?;
    match row {
        None => Err(StorageError::ProjectNotFound),
        Some((Some(organization), _)) => {
            Ok(RunnerHostOwner::Organization(OrganizationId(organization)))
        }
        Some((None, Some(user))) => Ok(RunnerHostOwner::User(UserId(user))),
        Some((None, None)) => Ok(RunnerHostOwner::Project(project_id)),
    }
}

async fn load(
    connection: &mut PgConnection,
    host_id: RunnerHostId,
) -> Result<Option<RunnerHostResponse>, StorageError> {
    let Some(row) = sqlx::query_as::<_, HostRow>(&format!(
        "SELECT {RUNNER_HOST_COLUMNS} FROM runner_hosts WHERE id = $1"
    ))
    .bind(host_id.0)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let agents = host_agents(connection, row.id).await?;
    let availability = availability(connection, row.id).await?;
    let mut host = row.into_response(agents)?;
    host.availability = availability;
    Ok(Some(host))
}

/// Host `host`'s last availability report, while it is fresh.
async fn availability(
    connection: &mut PgConnection,
    host: Uuid,
) -> Result<Option<RunnerHostAvailability>, StorageError> {
    let row: Option<(Json<ReportAvailabilityRequest>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT report, reported_at FROM runner_host_availability WHERE host_id = $1",
    )
    .bind(host)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row
        .map(|(Json(report), reported_at)| RunnerHostAvailability {
            report,
            reported_at,
        })
        .filter(|availability| availability.is_fresh(Utc::now())))
}

/// The enabled agents linked to host `host`.
async fn host_agents(
    connection: &mut PgConnection,
    host: Uuid,
) -> Result<Vec<AgentId>, StorageError> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM agents WHERE host_id = $1 AND disabled_at IS NULL ORDER BY name, id",
    )
    .bind(host)
    .fetch_all(&mut *connection)
    .await?;
    Ok(ids.into_iter().map(AgentId).collect())
}

#[derive(FromRow)]
struct OwnerRow {
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
}

impl OwnerRow {
    fn owner(&self) -> Option<RunnerHostOwner> {
        match (self.organization_id, self.user_id, self.project_id) {
            (Some(id), None, None) => Some(RunnerHostOwner::Organization(OrganizationId(id))),
            (None, Some(id), None) => Some(RunnerHostOwner::User(UserId(id))),
            (None, None, Some(id)) => Some(RunnerHostOwner::Project(ProjectId(id))),
            _ => None,
        }
    }
}

#[derive(FromRow)]
struct HostRow {
    id: Uuid,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    name: String,
    hardware: Json<BTreeMap<String, String>>,
    capacity: Json<BTreeMap<String, String>>,
    software: Json<BTreeMap<String, String>>,
    offer: Json<RunnerOffer>,
    registered_at: DateTime<Utc>,
    reported_at: DateTime<Utc>,
    public_key: Option<Vec<u8>>,
    trusted_at: Option<DateTime<Utc>>,
}

impl HostRow {
    fn into_response(self, agents: Vec<AgentId>) -> Result<RunnerHostResponse, StorageError> {
        let owner = OwnerRow {
            organization_id: self.organization_id,
            user_id: self.user_id,
            project_id: self.project_id,
        }
        .owner()
        .ok_or(StorageError::RunnerHostNotFound)?;
        Ok(RunnerHostResponse {
            id: RunnerHostId(self.id),
            owner,
            name: self.name,
            hardware: self.hardware.0,
            capacity: self.capacity.0,
            software: self.software.0,
            offer: self.offer.0,
            public_key: self.public_key.map(|key| {
                key.iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            }),
            trusted_at: self.trusted_at,
            agents,
            registered_at: self.registered_at,
            reported_at: self.reported_at,
            availability: None,
        })
    }
}
