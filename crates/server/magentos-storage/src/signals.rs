//! What concerns one agent, for its signal stream, and draining agents.

use magentos_contracts::{
    AgentCommand, AgentCommandRequest, AgentDrain, AgentId, AgentPrincipal, AgentSignals,
    HeldLease, PendingMessage, TaskId, UserId,
};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Audited, Executed, NewEvent, request_hash},
};

const AGENT_COMMAND_SCOPE: &str = "agents.command";

impl Store {
    /// What concerns `agent` now: the leases it holds, a revision of the
    /// work it could be given, and whether it is asked to drain.
    pub async fn agent_signals(&self, agent: AgentPrincipal) -> Result<AgentSignals, StorageError> {
        let mut transaction = self.begin_read().await?;
        let held: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT resource_id, epoch FROM leases
             WHERE resource_type = $1 AND holder_id = $2
               AND ended_at IS NULL AND expires_at > now()
             ORDER BY resource_id",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(agent.agent_id.0)
        .fetch_all(&mut *transaction)
        .await?;
        let ready_revision: Option<String> = sqlx::query_scalar(
            "SELECT md5(string_agg(entry, ',' ORDER BY entry)) FROM (
                 SELECT task.id::text || ':' || task.version AS entry FROM tasks task
                 JOIN repositories repository ON repository.id = task.repository_id
                 WHERE repository.project_id = $1 AND task.status = 'ready'
                   AND (task.assigned_agent_id IS NULL OR task.assigned_agent_id = $2)
                 UNION ALL
                 SELECT 'reserved:' || task_id::text FROM task_reservations
                 WHERE agent_id = $2 AND expires_at > now()
             ) AS work",
        )
        .bind(agent.project_id.0)
        .bind(agent.agent_id.0)
        .fetch_one(&mut *transaction)
        .await?;
        let draining: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_drains WHERE agent_id = $1)")
                .bind(agent.agent_id.0)
                .fetch_one(&mut *transaction)
                .await?;
        let messages: Vec<(Uuid, Uuid, i64, String)> = sqlx::query_as(
            "SELECT message.id, message.task_id, message.lease_epoch, message.body
             FROM attempt_messages message
             JOIN leases lease
                 ON lease.resource_type = $1 AND lease.resource_id = message.task_id
                AND lease.epoch = message.lease_epoch
             WHERE lease.holder_id = $2 AND lease.ended_at IS NULL
               AND lease.expires_at > now() AND message.delivered_at IS NULL
             ORDER BY message.created_at LIMIT 20",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(agent.agent_id.0)
        .fetch_all(&mut *transaction)
        .await?;
        Ok(AgentSignals {
            messages: messages
                .into_iter()
                .map(|(id, task, lease_epoch, body)| PendingMessage {
                    id,
                    task_id: TaskId(task),
                    lease_epoch,
                    body,
                })
                .collect(),
            held: held
                .into_iter()
                .map(|(task, lease_epoch)| HeldLease {
                    task_id: TaskId(task),
                    lease_epoch,
                })
                .collect(),
            ready_revision,
            draining,
        })
    }

    /// Asks an agent to drain, or to resume.
    pub async fn command_agent(
        &self,
        agent_id: AgentId,
        request: AgentCommandRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentDrain, StorageError> {
        let hash = request_hash(AGENT_COMMAND_SCOPE, &(agent_id, &request))?;
        self.run_command(
            AGENT_COMMAND_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let exists: Option<Uuid> =
                    sqlx::query_scalar("SELECT id FROM agents WHERE id = $1 FOR UPDATE")
                        .bind(agent_id.0)
                        .fetch_optional(&mut **transaction)
                        .await?;
                exists.ok_or(StorageError::AgentNotFound)?;
                let (statement, event_type) = match request.command {
                    AgentCommand::Drain => (
                        "INSERT INTO agent_drains (agent_id) VALUES ($1) ON CONFLICT DO NOTHING",
                        "io.magentos.agent.drain_requested.v1",
                    ),
                    AgentCommand::Resume => (
                        "DELETE FROM agent_drains WHERE agent_id = $1",
                        "io.magentos.agent.resumed.v1",
                    ),
                };
                sqlx::query(statement)
                    .bind(agent_id.0)
                    .execute(&mut **transaction)
                    .await?;
                let response = AgentDrain {
                    agent_id,
                    draining: request.command == AgentCommand::Drain,
                };
                let event = NewEvent::new(
                    "agent",
                    agent_id.0,
                    event_type,
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The agents asked to drain: all of them, or those of the projects
    /// `owner` owns.
    pub async fn list_draining_agents(
        &self,
        owner: Option<UserId>,
    ) -> Result<Vec<AgentId>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let agents: Vec<Uuid> = sqlx::query_scalar(
            "SELECT drain.agent_id FROM agent_drains drain
             JOIN agents agent ON agent.id = drain.agent_id
             JOIN projects project ON project.id = agent.project_id
             WHERE $1::uuid IS NULL OR project.user_id = $1
             ORDER BY drain.requested_at",
        )
        .bind(owner.map(|user| user.0))
        .fetch_all(&mut *transaction)
        .await?;
        Ok(agents.into_iter().map(AgentId).collect())
    }

    /// Whether `user` owns the project of `agent_id`.
    pub async fn owns_agent_project(
        &self,
        user: UserId,
        agent_id: AgentId,
    ) -> Result<bool, StorageError> {
        let mut transaction = self.begin_read().await?;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(
                 SELECT 1 FROM agents agent
                 JOIN projects project ON project.id = agent.project_id
                 WHERE agent.id = $1 AND project.user_id = $2
             )",
        )
        .bind(agent_id.0)
        .bind(user.0)
        .fetch_one(&mut *transaction)
        .await?)
    }
}
