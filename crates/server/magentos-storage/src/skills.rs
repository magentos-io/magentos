//! Skills: an organisation's catalogue, what each is assigned to, and the
//! set a task's agent receives.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentPrincipal, DeliveredSkill, ListSkillsResponse, OrganizationId, SKILL_DELIVERED,
    SkillAssignment, SkillDelivered, SkillResponse, SkillScope, SkillSource, SkillStatus, TaskId,
    TaskSkill, TaskSkillsResponse, UserId, ValidationError, description_of, validate_skill_body,
    validate_skill_name,
};
use magentos_domain::skills::{self, Candidate};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    LeaseRow, StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Audited, Executed, NewEvent, request_hash},
    ensure_task_in_project, organization_exists, verify_lease_holder,
};

const COLUMNS: &str = "id, organization_id, name, description, body, version, content_hash, \
                       status, source, approved_by, created_at, updated_at";

/// SHA-256 of a skill's body, in hex.
pub fn content_hash(body: &str) -> String {
    format!("{:x}", Sha256::digest(body.as_bytes()))
}

#[derive(sqlx::FromRow)]
struct SkillRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    description: String,
    body: String,
    version: i32,
    content_hash: String,
    status: String,
    source: Option<Json<SkillSource>>,
    approved_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl SkillRow {
    fn into_response(self) -> SkillResponse {
        SkillResponse {
            id: self.id,
            organization_id: OrganizationId(self.organization_id),
            name: self.name,
            description: self.description,
            body: self.body,
            version: self.version,
            content_hash: self.content_hash,
            status: if self.status == "approved" {
                SkillStatus::Approved
            } else {
                SkillStatus::Draft
            },
            source: self.source.map(|source| source.0),
            approved_by: self.approved_by.map(UserId),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

async fn fetch(connection: &mut PgConnection, id: Uuid) -> Result<SkillResponse, StorageError> {
    sqlx::query_as::<_, SkillRow>(&format!("SELECT {COLUMNS} FROM skills WHERE id = $1"))
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?
        .map(SkillRow::into_response)
        .ok_or(StorageError::SkillNotFound)
}

impl Store {
    /// Creates a draft skill in an organisation, written by hand or read from
    /// `source`. Its name is the front matter's, and must be `name`.
    pub async fn create_skill(
        &self,
        organization_id: OrganizationId,
        name: &str,
        body: &str,
        source: Option<SkillSource>,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SkillResponse, StorageError> {
        validate_skill_name(name).map_err(StorageError::InvalidRequest)?;
        validate_skill_body(body).map_err(StorageError::InvalidRequest)?;
        if !organization_exists(&self.pool, organization_id.0).await? {
            return Err(StorageError::OrganizationNotFound);
        }
        let hash = request_hash("skills.create", &(organization_id, name, body, &source))?;
        self.run_command(
            "skills.create",
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let id = Uuid::new_v4();
                let inserted = sqlx::query(
                    "INSERT INTO skills
                         (id, organization_id, name, description, body, content_hash, source, created_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (organization_id, name) DO NOTHING",
                )
                .bind(id)
                .bind(organization_id.0)
                .bind(name)
                .bind(description_of(body))
                .bind(body)
                .bind(content_hash(body))
                .bind(source.as_ref().map(Json))
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await?;
                if inserted.rows_affected() == 0 {
                    return Err(StorageError::NameTaken);
                }
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "skill",
                    id,
                    "io.magentos.skill.created.v1",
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

    /// Replaces a skill's body. A changed body is a new version and a draft
    /// again, whoever approved the last; the same body changes nothing.
    pub async fn update_skill(
        &self,
        id: Uuid,
        body: &str,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SkillResponse, StorageError> {
        validate_skill_body(body).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash("skills.update", &(id, body))?;
        self.run_command(
            "skills.update",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let current = lock(transaction, id).await?;
                if current.content_hash == content_hash(body) {
                    return Ok(Executed {
                        response: current,
                        events: Vec::new(),
                    });
                }
                sqlx::query(
                    "UPDATE skills
                     SET body = $2, description = $3, content_hash = $4, version = version + 1,
                         status = 'draft', approved_by = NULL, updated_at = now()
                     WHERE id = $1",
                )
                .bind(id)
                .bind(body)
                .bind(description_of(body))
                .bind(content_hash(body))
                .execute(&mut **transaction)
                .await?;
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "skill",
                    id,
                    "io.magentos.skill.updated.v1",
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

    /// Approves a draft: from now on the runner receives it. The caller scans
    /// first; a body changed since is refused, so a person approves what they
    /// read (`expected_hash`).
    pub async fn approve_skill(
        &self,
        id: Uuid,
        expected_hash: &str,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SkillResponse, StorageError> {
        let hash = request_hash("skills.approve", &(id, expected_hash))?;
        self.run_command(
            "skills.approve",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let current = lock(transaction, id).await?;
                if current.content_hash != expected_hash {
                    return Err(StorageError::InvalidRequest(ValidationError::InvalidSkill(
                        "the skill changed since it was read".to_owned(),
                    )));
                }
                if current.status == SkillStatus::Approved {
                    return Ok(Executed {
                        response: current,
                        events: Vec::new(),
                    });
                }
                sqlx::query(
                    "UPDATE skills SET status = 'approved', approved_by = $2, updated_at = now()
                     WHERE id = $1",
                )
                .bind(id)
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await?;
                let response = fetch(transaction, id).await?;
                let event = NewEvent::new(
                    "skill",
                    id,
                    "io.magentos.skill.approved.v1",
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

    /// Deletes a skill and its assignments.
    pub async fn delete_skill(
        &self,
        id: Uuid,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<(), StorageError> {
        let hash = request_hash("skills.delete", &id)?;
        let _: SkillDeleted = self
            .run_command(
                "skills.delete",
                idempotency_key,
                &hash,
                200,
                async |transaction| {
                    let current = lock(transaction, id).await?;
                    sqlx::query("DELETE FROM skills WHERE id = $1")
                        .bind(id)
                        .execute(&mut **transaction)
                        .await?;
                    let event = NewEvent::new(
                        "skill",
                        id,
                        "io.magentos.skill.deleted.v1",
                        &Audited::new(actor, &summary(&current)),
                    )?;
                    Ok(Executed {
                        response: SkillDeleted { id },
                        events: vec![event],
                    })
                },
            )
            .await?;
        Ok(())
    }

    /// One skill.
    pub async fn get_skill(&self, id: Uuid) -> Result<SkillResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        let found = fetch(&mut transaction, id).await;
        transaction.commit().await?;
        found
    }

    /// An organisation's skills, by name.
    pub async fn list_skills(
        &self,
        organization_id: OrganizationId,
    ) -> Result<ListSkillsResponse, StorageError> {
        if !organization_exists(&self.pool, organization_id.0).await? {
            return Err(StorageError::OrganizationNotFound);
        }
        let rows = sqlx::query_as::<_, SkillRow>(&format!(
            "SELECT {COLUMNS} FROM skills WHERE organization_id = $1 ORDER BY name"
        ))
        .bind(organization_id.0)
        .fetch_all(&self.pool)
        .await?;
        Ok(ListSkillsResponse {
            skills: rows.into_iter().map(SkillRow::into_response).collect(),
        })
    }

    /// Assigns a skill to a project, repository, or agent of its
    /// organisation.
    pub async fn assign_skill(
        &self,
        id: Uuid,
        assignment: SkillAssignment,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SkillAssignment, StorageError> {
        let hash = request_hash("skills.assign", &(id, assignment))?;
        self.run_command(
            "skills.assign",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let skill = lock(transaction, id).await?;
                if !target_in_organization(transaction, assignment, skill.organization_id.0).await?
                {
                    return Err(StorageError::InvalidRequest(ValidationError::InvalidSkill(
                        format!(
                            "no such {} in the skill's organisation",
                            assignment.scope.as_str()
                        ),
                    )));
                }
                let inserted = sqlx::query(
                    "INSERT INTO skill_assignments (skill_id, scope, scope_id, assigned_by)
                     VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(assignment.scope.as_str())
                .bind(assignment.scope_id)
                .bind(actor.map(|actor| actor.0))
                .execute(&mut **transaction)
                .await?;
                let events = if inserted.rows_affected() == 0 {
                    Vec::new()
                } else {
                    vec![NewEvent::new(
                        "skill",
                        id,
                        "io.magentos.skill.assigned.v1",
                        &Audited::new(actor, &assignment),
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

    /// Takes a skill off what it was assigned to.
    pub async fn unassign_skill(
        &self,
        id: Uuid,
        assignment: SkillAssignment,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SkillAssignment, StorageError> {
        let hash = request_hash("skills.unassign", &(id, assignment))?;
        self.run_command(
            "skills.unassign",
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock(transaction, id).await?;
                let removed = sqlx::query(
                    "DELETE FROM skill_assignments
                     WHERE skill_id = $1 AND scope = $2 AND scope_id = $3",
                )
                .bind(id)
                .bind(assignment.scope.as_str())
                .bind(assignment.scope_id)
                .execute(&mut **transaction)
                .await?;
                let events = if removed.rows_affected() == 0 {
                    Vec::new()
                } else {
                    vec![NewEvent::new(
                        "skill",
                        id,
                        "io.magentos.skill.unassigned.v1",
                        &Audited::new(actor, &assignment),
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

    /// What a skill is assigned to.
    pub async fn list_skill_assignments(
        &self,
        id: Uuid,
    ) -> Result<Vec<SkillAssignment>, StorageError> {
        let mut transaction = self.begin_read().await?;
        fetch(&mut transaction, id).await?;
        let rows: Vec<(String, Uuid)> = sqlx::query_as(
            "SELECT scope, scope_id FROM skill_assignments WHERE skill_id = $1
             ORDER BY scope, scope_id",
        )
        .bind(id)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(rows
            .into_iter()
            .map(|(scope, scope_id)| SkillAssignment {
                scope: scope_of(&scope),
                scope_id,
            })
            .collect())
    }

    /// The approved skills the agent holding the task's lease at
    /// `lease_epoch` receives: those assigned to the task's project, its
    /// repository, or the agent, one per name, the most specific winning.
    ///
    /// Handing them over is recorded as an event of names and versions, never
    /// of bodies, so analytics can relate outcomes to what an agent was given.
    pub async fn task_skills(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
    ) -> Result<TaskSkillsResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        ensure_task_in_project(&mut transaction, task_id, agent.project_id).await?;
        let lease = sqlx::query_as::<_, LeaseRow>(
            "SELECT holder_id, epoch, expires_at, holder_harness, holder_model FROM leases
             WHERE resource_type = $1 AND resource_id = $2",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(task_id.0)
        .fetch_optional(&mut *transaction)
        .await?;
        let lease = verify_lease_holder(lease, agent.agent_id.0, lease_epoch)?;
        if lease.expires_at <= Utc::now() {
            return Err(StorageError::LeaseExpired);
        }
        let repository: Uuid = sqlx::query_scalar("SELECT repository_id FROM tasks WHERE id = $1")
            .bind(task_id.0)
            .fetch_one(&mut *transaction)
            .await?;
        let rows: Vec<(Uuid, String, i32, String, String, String)> = sqlx::query_as(
            "SELECT skill.id, skill.name, skill.version, skill.content_hash, skill.body,
                    assignment.scope
             FROM skill_assignments assignment
             JOIN skills skill ON skill.id = assignment.skill_id
             JOIN projects project ON project.organization_id = skill.organization_id
             WHERE skill.status = 'approved' AND project.id = $1
               AND ((assignment.scope = 'project' AND assignment.scope_id = $1)
                 OR (assignment.scope = 'repository' AND assignment.scope_id = $2)
                 OR (assignment.scope = 'agent' AND assignment.scope_id = $3))",
        )
        .bind(agent.project_id.0)
        .bind(repository)
        .bind(agent.agent_id.0)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let mut ids = std::collections::HashMap::new();
        let candidates = rows
            .into_iter()
            .map(|(skill_id, name, version, hash, body, scope)| {
                ids.insert(name.clone(), skill_id);
                let scope = scope_of(&scope);
                Candidate {
                    skill: TaskSkill {
                        name,
                        version,
                        content_hash: hash,
                        body,
                        scope,
                    },
                    scope,
                }
            })
            .collect();
        let skills = skills::resolve(candidates);
        if !skills.is_empty() {
            self.record_skills_delivered(task_id, lease_epoch, &skills, &ids)
                .await?;
        }
        Ok(TaskSkillsResponse { skills })
    }

    async fn record_skills_delivered(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
        skills: &[TaskSkill],
        ids: &std::collections::HashMap<String, Uuid>,
    ) -> Result<(), StorageError> {
        let delivered = SkillDelivered {
            task_id,
            lease_epoch,
            skills: skills
                .iter()
                .map(|skill| DeliveredSkill {
                    skill_id: ids.get(&skill.name).copied().unwrap_or_default(),
                    name: skill.name.clone(),
                    version: skill.version,
                    scope: skill.scope,
                })
                .collect(),
        };
        // One event per lease and set of versions: a retried read adds none.
        let key = format!(
            "skill-delivered:{}:{}:{}",
            task_id.0,
            lease_epoch,
            content_hash(&serde_json::to_string(&delivered.skills).unwrap_or_default())
        );
        let hash = request_hash(SKILL_DELIVERED, &delivered)?;
        let _: SkillDelivered = self
            .run_command(SKILL_DELIVERED, &key, &hash, 200, async |_transaction| {
                let event = NewEvent::new("task", task_id.0, SKILL_DELIVERED, &delivered)?;
                Ok(Executed {
                    response: delivered.clone(),
                    events: vec![event],
                })
            })
            .await?;
        Ok(())
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SkillDeleted {
    id: Uuid,
}

/// What an event says of a skill: never its body.
#[derive(serde::Serialize)]
struct Summary<'a> {
    id: Uuid,
    organization_id: OrganizationId,
    name: &'a str,
    version: i32,
    content_hash: &'a str,
    status: SkillStatus,
}

fn summary(skill: &SkillResponse) -> Summary<'_> {
    Summary {
        id: skill.id,
        organization_id: skill.organization_id,
        name: &skill.name,
        version: skill.version,
        content_hash: &skill.content_hash,
        status: skill.status,
    }
}

/// Reads a skill under a row lock.
async fn lock(connection: &mut PgConnection, id: Uuid) -> Result<SkillResponse, StorageError> {
    sqlx::query_as::<_, SkillRow>(&format!(
        "SELECT {COLUMNS} FROM skills WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    .map(SkillRow::into_response)
    .ok_or(StorageError::SkillNotFound)
}

fn scope_of(scope: &str) -> SkillScope {
    match scope {
        "repository" => SkillScope::Repository,
        "agent" => SkillScope::Agent,
        _ => SkillScope::Project,
    }
}

/// Whether the assignment's target exists in the organisation.
async fn target_in_organization(
    connection: &mut PgConnection,
    assignment: SkillAssignment,
    organization_id: Uuid,
) -> Result<bool, StorageError> {
    let query = match assignment.scope {
        SkillScope::Project => {
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = $1 AND organization_id = $2)"
        }
        SkillScope::Repository => {
            "SELECT EXISTS(SELECT 1 FROM repositories r JOIN projects p ON p.id = r.project_id
                           WHERE r.id = $1 AND p.organization_id = $2)"
        }
        SkillScope::Agent => {
            "SELECT EXISTS(SELECT 1 FROM agents a JOIN projects p ON p.id = a.project_id
                           WHERE a.id = $1 AND p.organization_id = $2)"
        }
    };
    Ok(sqlx::query_scalar(query)
        .bind(assignment.scope_id)
        .bind(organization_id)
        .fetch_one(&mut *connection)
        .await?)
}
