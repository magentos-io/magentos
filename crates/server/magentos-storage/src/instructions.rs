//! Instructions: an organisation's blocks of the system prompt, what each is
//! assigned to, and the set a task's agent receives.
//!
//! The database holds one block per name at each node, a lock only at the
//! organisation, and the name each assignment copies. This module holds the
//! rest under an advisory lock per name: no lower block of a locked name, and
//! no lock over existing lower ones.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentPrincipal, CreateInstructionRequest, DeliveredInstruction, INSTRUCTIONS_DELIVERED,
    InstructionAssignment, InstructionResponse, InstructionScope, InstructionStatus,
    InstructionsDelivered, ListInstructionsResponse, MAX_TASK_INSTRUCTIONS_BYTES, OrganizationId,
    ScopeInstructionsResponse, TaskId, TaskInstruction, TaskInstructionsResponse,
    UpdateInstructionRequest, UserId, ValidationError, validate_instruction_assignment,
    validate_instruction_body, validate_instruction_description, validate_instruction_name,
};
use magentos_domain::instructions;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    inventory::{content_hash, held_task, target_in_organization},
    organization_exists,
};

const COLUMNS: &str = "id, organization_id, name, description, body, version, content_hash, \
                       status, approved_by, created_at, updated_at";

/// The constraint that keeps one block per name at a node.
const ONE_PER_NAME: &str = "instruction_assignments_one_per_name";

#[derive(sqlx::FromRow)]
struct InstructionRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    description: String,
    body: String,
    version: i32,
    content_hash: String,
    status: String,
    approved_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl InstructionRow {
    fn into_response(self) -> InstructionResponse {
        InstructionResponse {
            id: self.id,
            organization_id: OrganizationId(self.organization_id),
            name: self.name,
            description: self.description,
            body: self.body,
            version: self.version,
            content_hash: self.content_hash,
            status: if self.status == "approved" {
                InstructionStatus::Approved
            } else {
                InstructionStatus::Draft
            },
            approved_by: self.approved_by.map(UserId),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

async fn fetch(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<InstructionResponse, StorageError> {
    sqlx::query_as::<_, InstructionRow>(&format!(
        "SELECT {COLUMNS} FROM instructions WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    .map(InstructionRow::into_response)
    .ok_or(StorageError::InstructionNotFound)
}

/// Reads an instruction under a row lock.
async fn lock(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<InstructionResponse, StorageError> {
    sqlx::query_as::<_, InstructionRow>(&format!(
        "SELECT {COLUMNS} FROM instructions WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    .map(InstructionRow::into_response)
    .ok_or(StorageError::InstructionNotFound)
}

impl Store {
    /// Creates a draft instruction in an organisation. Its name need not be
    /// unique there: a block of the same name assigned lower replaces it.
    pub async fn create_instruction(
        &self,
        organization_id: OrganizationId,
        request: &CreateInstructionRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<InstructionResponse, StorageError> {
        validate_instruction_name(&request.name).map_err(StorageError::InvalidRequest)?;
        validate_instruction_description(&request.description)
            .map_err(StorageError::InvalidRequest)?;
        validate_instruction_body(&request.body).map_err(StorageError::InvalidRequest)?;
        if !organization_exists(&self.pool, organization_id.0).await? {
            return Err(StorageError::OrganizationNotFound);
        }
        let hash = request_hash("instructions.create", &(organization_id, request))?;
        self.run_command(
            "instructions.create",
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO instructions
                         (id, organization_id, name, description, body, content_hash, created_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(id)
                .bind(organization_id.0)
                .bind(&request.name)
                .bind(&request.description)
                .bind(&request.body)
                .bind(content_hash(&request.body))
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await?;
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "instruction",
                    id,
                    "io.magentos.instruction.created.v1",
                    &Audited::new(actor, &summary(&response)),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Replaces an instruction's description and body. A changed body is a
    /// new version and a draft again, whoever approved the last, so tasks stop
    /// receiving it until it is approved again; the same text changes nothing.
    pub async fn update_instruction(
        &self,
        id: Uuid,
        request: &UpdateInstructionRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<InstructionResponse, StorageError> {
        validate_instruction_description(&request.description)
            .map_err(StorageError::InvalidRequest)?;
        validate_instruction_body(&request.body).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash("instructions.update", &(id, request))?;
        self.run_command(
            "instructions.update",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let current = lock(transaction, id).await?;
                let body_changed = current.content_hash != content_hash(&request.body);
                if !body_changed && current.description == request.description {
                    return Ok(Executed {
                        response: current,
                        events: Vec::new(),
                    });
                }
                sqlx::query(
                    "UPDATE instructions
                     SET description = $2, updated_at = now(),
                         body = $3, content_hash = $4,
                         version = version + CASE WHEN $5 THEN 1 ELSE 0 END,
                         status = CASE WHEN $5 THEN 'draft' ELSE status END,
                         approved_by = CASE WHEN $5 THEN NULL ELSE approved_by END
                     WHERE id = $1",
                )
                .bind(id)
                .bind(&request.description)
                .bind(&request.body)
                .bind(content_hash(&request.body))
                .bind(body_changed)
                .execute(&mut **transaction)
                .await?;
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "instruction",
                    id,
                    "io.magentos.instruction.updated.v1",
                    &Audited::new(actor, &summary(&response)),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Approves a draft: from now on tasks receive it. The caller scans first;
    /// a body changed since is refused, so a person approves what they read.
    pub async fn approve_instruction(
        &self,
        id: Uuid,
        expected_hash: &str,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<InstructionResponse, StorageError> {
        let hash = request_hash("instructions.approve", &(id, expected_hash))?;
        self.run_command(
            "instructions.approve",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let current = lock(transaction, id).await?;
                if current.content_hash != expected_hash {
                    return Err(StorageError::InvalidRequest(
                        ValidationError::InvalidInstruction(
                            "the instruction changed since it was read".to_owned(),
                        ),
                    ));
                }
                if current.status == InstructionStatus::Approved {
                    return Ok(Executed {
                        response: current,
                        events: Vec::new(),
                    });
                }
                sqlx::query(
                    "UPDATE instructions SET status = 'approved', approved_by = $2,
                         updated_at = now()
                     WHERE id = $1",
                )
                .bind(id)
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await?;
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "instruction",
                    id,
                    "io.magentos.instruction.approved.v1",
                    &Audited::new(actor, &summary(&response)),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Deletes an instruction and its assignments.
    pub async fn delete_instruction(
        &self,
        id: Uuid,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<(), StorageError> {
        let hash = request_hash("instructions.delete", &id)?;
        let _: InstructionDeleted = self
            .run_command(
                "instructions.delete",
                idempotency_key,
                &hash,
                200,
                async |transaction| {
                    let current = lock(transaction, id).await?;
                    sqlx::query("DELETE FROM instructions WHERE id = $1")
                        .bind(id)
                        .execute(&mut **transaction)
                        .await?;
                    let event = NewEvent::new(
                        "instruction",
                        id,
                        "io.magentos.instruction.deleted.v1",
                        &Audited::new(actor, &summary(&current)),
                    )?;
                    Ok(Executed {
                        response: InstructionDeleted { id },
                        events: vec![event],
                    })
                },
            )
            .await?;
        Ok(())
    }

    /// One instruction.
    pub async fn get_instruction(&self, id: Uuid) -> Result<InstructionResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        let found = fetch(&mut transaction, id).await;
        transaction.commit().await?;
        found
    }

    /// An organisation's instructions, by name, then by creation.
    pub async fn list_instructions(
        &self,
        organization_id: OrganizationId,
    ) -> Result<ListInstructionsResponse, StorageError> {
        if !organization_exists(&self.pool, organization_id.0).await? {
            return Err(StorageError::OrganizationNotFound);
        }
        let rows = sqlx::query_as::<_, InstructionRow>(&format!(
            "SELECT {COLUMNS} FROM instructions WHERE organization_id = $1
             ORDER BY name, created_at, id"
        ))
        .bind(organization_id.0)
        .fetch_all(&self.pool)
        .await?;
        Ok(ListInstructionsResponse {
            instructions: rows
                .into_iter()
                .map(InstructionRow::into_response)
                .collect(),
        })
    }

    /// Assigns an instruction to its organisation, or to a project,
    /// repository, or agent of it. Assigning it again to the same node with
    /// another `locked` locks or unlocks it.
    ///
    /// Refused: a lower block of a name the organisation locked, a lock over
    /// existing lower blocks of the name (remove them first), a second block
    /// of the name at the node, and a node whose blocks would be over the
    /// limits a task receives.
    pub async fn assign_instruction(
        &self,
        id: Uuid,
        assignment: InstructionAssignment,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<InstructionAssignment, StorageError> {
        validate_instruction_assignment(&assignment).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash("instructions.assign", &(id, assignment))?;
        self.run_command(
            "instructions.assign",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let instruction = lock(transaction, id).await?;
                let organization_id = instruction.organization_id.0;
                let name = instruction.name.as_str();
                if !target_in_organization(
                    transaction,
                    assignment.scope.as_str(),
                    assignment.scope_id,
                    organization_id,
                )
                .await?
                {
                    return Err(StorageError::InvalidRequest(
                        ValidationError::InvalidInstruction(format!(
                            "no such {} in the instruction's organisation",
                            assignment.scope.as_str()
                        )),
                    ));
                }
                // Everything that touches a name in an organisation, one at a
                // time: a lock and a lower assignment cannot both pass.
                lock_name(transaction, organization_id, name).await?;
                let locked_above: bool = sqlx::query_scalar(
                    "SELECT EXISTS(
                         SELECT 1 FROM instruction_assignments a
                         JOIN instructions i ON i.id = a.instruction_id
                         WHERE i.organization_id = $1 AND a.name = $2
                           AND a.scope = 'organization' AND a.locked)",
                )
                .bind(organization_id)
                .bind(name)
                .fetch_one(&mut **transaction)
                .await?;
                if assignment.scope != InstructionScope::Organization && locked_above {
                    return Err(StorageError::InstructionLocked {
                        name: name.to_owned(),
                    });
                }
                if assignment.locked {
                    let below: bool = sqlx::query_scalar(
                        "SELECT EXISTS(
                             SELECT 1 FROM instruction_assignments a
                             JOIN instructions i ON i.id = a.instruction_id
                             WHERE i.organization_id = $1 AND a.name = $2
                               AND a.scope <> 'organization')",
                    )
                    .bind(organization_id)
                    .bind(name)
                    .fetch_one(&mut **transaction)
                    .await?;
                    if below {
                        return Err(StorageError::InstructionLocked {
                            name: name.to_owned(),
                        });
                    }
                }
                let written = sqlx::query(
                    "INSERT INTO instruction_assignments
                         (instruction_id, name, scope, scope_id, locked, assigned_by)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (instruction_id, scope, scope_id) DO UPDATE
                         SET locked = EXCLUDED.locked, assigned_by = EXCLUDED.assigned_by,
                             assigned_at = now()
                         WHERE instruction_assignments.locked IS DISTINCT FROM EXCLUDED.locked",
                )
                .bind(id)
                .bind(name)
                .bind(assignment.scope.as_str())
                .bind(assignment.scope_id)
                .bind(assignment.locked)
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await
                .map_err(|error| match error {
                    sqlx::Error::Database(database)
                        if database.constraint() == Some(ONE_PER_NAME) =>
                    {
                        StorageError::InstructionNameTakenAtScope {
                            name: name.to_owned(),
                        }
                    }
                    other => StorageError::Database(other),
                })?;
                if written.rows_affected() == 0 {
                    return Ok(Executed {
                        response: assignment,
                        events: Vec::new(),
                    });
                }
                // What the node would receive with this block approved; the
                // pair of a repository and an agent is checked on delivery.
                let nodes = nodes_of(transaction, assignment.scope, assignment.scope_id).await?;
                let blocks = candidates(transaction, nodes, Some(id)).await?;
                instructions::check(&instructions::winners(blocks))
                    .map_err(StorageError::InstructionsTooLarge)?;
                let event = NewEvent::new(
                    "instruction",
                    id,
                    "io.magentos.instruction.assigned.v1",
                    &Audited::new(actor, &AssignmentSummary::new(name, assignment)),
                )?;
                Ok(Executed {
                    response: assignment,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Takes an instruction off a node.
    pub async fn unassign_instruction(
        &self,
        id: Uuid,
        scope: InstructionScope,
        scope_id: Uuid,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<InstructionAssignment, StorageError> {
        let hash = request_hash("instructions.unassign", &(id, scope, scope_id))?;
        self.run_command(
            "instructions.unassign",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let instruction = lock(transaction, id).await?;
                lock_name(
                    transaction,
                    instruction.organization_id.0,
                    &instruction.name,
                )
                .await?;
                let removed: Option<bool> = sqlx::query_scalar(
                    "DELETE FROM instruction_assignments
                     WHERE instruction_id = $1 AND scope = $2 AND scope_id = $3
                     RETURNING locked",
                )
                .bind(id)
                .bind(scope.as_str())
                .bind(scope_id)
                .fetch_optional(&mut **transaction)
                .await?;
                let assignment = InstructionAssignment {
                    scope,
                    scope_id,
                    locked: removed.unwrap_or(false),
                };
                let events = if removed.is_none() {
                    Vec::new()
                } else {
                    vec![NewEvent::new(
                        "instruction",
                        id,
                        "io.magentos.instruction.unassigned.v1",
                        &Audited::new(
                            actor,
                            &AssignmentSummary::new(&instruction.name, assignment),
                        ),
                    )?]
                };
                Ok(Executed {
                    response: assignment,
                    events,
                })
            },
        )
        .await
    }

    /// What an instruction is assigned to.
    pub async fn list_instruction_assignments(
        &self,
        id: Uuid,
    ) -> Result<Vec<InstructionAssignment>, StorageError> {
        let mut transaction = self.begin_read().await?;
        fetch(&mut transaction, id).await?;
        let rows: Vec<(String, Uuid, bool)> = sqlx::query_as(
            "SELECT scope, scope_id, locked FROM instruction_assignments
             WHERE instruction_id = $1 ORDER BY scope, scope_id",
        )
        .bind(id)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(rows
            .into_iter()
            .filter_map(|(scope, scope_id, locked)| {
                Some(InstructionAssignment {
                    scope: InstructionScope::parse(&scope)?,
                    scope_id,
                    locked,
                })
            })
            .collect())
    }

    /// The approved blocks the agent holding the task's lease at
    /// `lease_epoch` receives, in the order of delivery: those assigned to the
    /// task's organisation, project, repository, or agent, one per name.
    ///
    /// Over the limits is an error, never a cut. Handing them over is recorded
    /// as an event of names, versions, and hashes, never of text.
    pub async fn task_instructions(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
    ) -> Result<TaskInstructionsResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        let task = held_task(&mut transaction, task_id, agent, lease_epoch).await?;
        let nodes = Nodes {
            organization_id: task.organization_id,
            project_id: Some(task.project_id),
            repository_id: Some(task.repository_id),
            agent_id: Some(task.agent_id),
        };
        let blocks = candidates(&mut transaction, nodes, None).await?;
        transaction.commit().await?;

        let delivered =
            instructions::resolve(blocks).map_err(StorageError::InstructionsTooLarge)?;
        if !delivered.is_empty() {
            self.record_instructions_delivered(task_id, lease_epoch, &delivered)
                .await?;
        }
        Ok(TaskInstructionsResponse {
            rendered_bytes: rendered_bytes(&delivered),
            instructions: delivered,
        })
    }

    /// What the tasks of a node receive, and where each block comes from. An
    /// agent's view leaves out repositories, which depend on the task.
    pub async fn scope_instructions(
        &self,
        scope: InstructionScope,
        scope_id: Uuid,
    ) -> Result<ScopeInstructionsResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        let nodes = nodes_of(&mut transaction, scope, scope_id).await?;
        let blocks = candidates(&mut transaction, nodes, None).await?;
        transaction.commit().await?;
        let rendered = rendered_bytes(&instructions::winners(blocks.clone()));
        Ok(ScopeInstructionsResponse {
            entries: instructions::effective(blocks, (scope, scope_id)),
            rendered_bytes: rendered,
            limit_bytes: u32::try_from(MAX_TASK_INSTRUCTIONS_BYTES).unwrap_or(u32::MAX),
        })
    }

    async fn record_instructions_delivered(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
        delivered: &[TaskInstruction],
    ) -> Result<(), StorageError> {
        let delivered = InstructionsDelivered {
            task_id,
            lease_epoch,
            instructions: delivered
                .iter()
                .map(|block| DeliveredInstruction {
                    instruction_id: block.instruction_id,
                    name: block.name.clone(),
                    version: block.version,
                    content_hash: block.content_hash.clone(),
                    scope: block.scope,
                    scope_id: block.scope_id,
                })
                .collect(),
        };
        // One event per lease and set of versions: a retried read adds none.
        let key = format!(
            "instruction-delivered:{}:{}:{}",
            task_id.0,
            lease_epoch,
            content_hash(&serde_json::to_string(&delivered.instructions)?)
        );
        let hash = request_hash(INSTRUCTIONS_DELIVERED, &delivered)?;
        let _: InstructionsDelivered = self
            .run_command(
                INSTRUCTIONS_DELIVERED,
                &key,
                &hash,
                200,
                async |_transaction| {
                    let event =
                        NewEvent::new("task", task_id.0, INSTRUCTIONS_DELIVERED, &delivered)?;
                    Ok(Executed {
                        response: delivered.clone(),
                        events: vec![event],
                    })
                },
            )
            .await?;
        Ok(())
    }
}

fn rendered_bytes(blocks: &[TaskInstruction]) -> u32 {
    u32::try_from(instructions::render(blocks).len()).unwrap_or(u32::MAX)
}

/// Serializes every change to a name in an organisation.
async fn lock_name(
    connection: &mut PgConnection,
    organization_id: Uuid,
    name: &str,
) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("instruction-name:{organization_id}:{name}"))
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// A node and the nodes above it.
#[derive(Clone, Copy, Debug)]
struct Nodes {
    organization_id: Uuid,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    agent_id: Option<Uuid>,
}

/// The chain of a node: its organisation, and its project when it has one.
async fn nodes_of(
    connection: &mut PgConnection,
    scope: InstructionScope,
    scope_id: Uuid,
) -> Result<Nodes, StorageError> {
    let (query, missing) = match scope {
        InstructionScope::Organization => (
            "SELECT id, NULL::uuid FROM organizations WHERE id = $1",
            StorageError::OrganizationNotFound,
        ),
        InstructionScope::Project => (
            "SELECT organization_id, id FROM projects WHERE id = $1",
            StorageError::ProjectNotFound,
        ),
        InstructionScope::Repository => (
            "SELECT p.organization_id, p.id FROM repositories r
             JOIN projects p ON p.id = r.project_id WHERE r.id = $1",
            StorageError::RepositoryNotFound,
        ),
        InstructionScope::Agent => (
            "SELECT p.organization_id, p.id FROM agents a
             JOIN projects p ON p.id = a.project_id WHERE a.id = $1",
            StorageError::AgentNotFound,
        ),
    };
    let (organization_id, project_id): (Uuid, Option<Uuid>) = sqlx::query_as(query)
        .bind(scope_id)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(missing)?;
    Ok(Nodes {
        organization_id,
        project_id,
        repository_id: (scope == InstructionScope::Repository).then_some(scope_id),
        agent_id: (scope == InstructionScope::Agent).then_some(scope_id),
    })
}

/// The approved blocks assigned to the nodes, and `also` whatever its status.
async fn candidates(
    connection: &mut PgConnection,
    nodes: Nodes,
    also: Option<Uuid>,
) -> Result<Vec<TaskInstruction>, StorageError> {
    let rows: Vec<CandidateRow> = sqlx::query_as(
        "SELECT i.id, i.name, i.version, i.content_hash, i.body, a.scope, a.scope_id, a.locked
         FROM instruction_assignments a
         JOIN instructions i ON i.id = a.instruction_id
         WHERE i.organization_id = $1
           AND (i.status = 'approved' OR i.id = $5)
           AND (   (a.scope = 'organization' AND a.scope_id = $1)
                OR (a.scope = 'project'      AND a.scope_id = $2)
                OR (a.scope = 'repository'   AND a.scope_id = $3)
                OR (a.scope = 'agent'        AND a.scope_id = $4))
         ORDER BY i.name, a.scope, a.scope_id",
    )
    .bind(nodes.organization_id)
    .bind(nodes.project_id)
    .bind(nodes.repository_id)
    .bind(nodes.agent_id)
    .bind(also)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(TaskInstruction {
                scope: InstructionScope::parse(&row.scope)?,
                instruction_id: row.id,
                name: row.name,
                version: row.version,
                content_hash: row.content_hash,
                body: row.body,
                scope_id: row.scope_id,
                locked: row.locked,
            })
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct CandidateRow {
    id: Uuid,
    name: String,
    version: i32,
    content_hash: String,
    body: String,
    scope: String,
    scope_id: Uuid,
    locked: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct InstructionDeleted {
    id: Uuid,
}

/// What an event says of an instruction: never its body.
#[derive(serde::Serialize)]
struct Summary<'a> {
    id: Uuid,
    organization_id: OrganizationId,
    name: &'a str,
    version: i32,
    content_hash: &'a str,
    status: InstructionStatus,
}

fn summary(instruction: &InstructionResponse) -> Summary<'_> {
    Summary {
        id: instruction.id,
        organization_id: instruction.organization_id,
        name: &instruction.name,
        version: instruction.version,
        content_hash: &instruction.content_hash,
        status: instruction.status,
    }
}

/// What an event says of an assignment.
#[derive(serde::Serialize)]
struct AssignmentSummary<'a> {
    name: &'a str,
    scope: InstructionScope,
    scope_id: Uuid,
    locked: bool,
}

impl<'a> AssignmentSummary<'a> {
    fn new(name: &'a str, assignment: InstructionAssignment) -> Self {
        Self {
            name,
            scope: assignment.scope,
            scope_id: assignment.scope_id,
            locked: assignment.locked,
        }
    }
}
