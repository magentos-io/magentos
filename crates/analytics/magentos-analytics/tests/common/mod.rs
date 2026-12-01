//! Events of a task's life, shared by the tests that need facts.

// Each test crate compiles this module and uses part of it; `expect` would
// fail in the crates that use all of it.
#![allow(dead_code, reason = "each test crate uses part of the shared fixture")]

use chrono::{DateTime, Duration, TimeZone, Utc};
use magentos_analytics::{Pipeline, ingest, projections};
use magentos_contracts::{
    AgentId, ChangeId, EventEnvelope, TASK_CHANGE_PROPOSED, TASK_CLAIMED, TASK_COMPLETED,
    TASK_LEASE_EXPIRED, TaskChangeEnded, TaskChangeProposed, TaskClaimed, TaskId, TaskLeaseExpired,
    Trust,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

pub struct Ids {
    pub project: Uuid,
    pub repository: Uuid,
    pub task: Uuid,
    pub agent: Uuid,
    pub change: Uuid,
}

impl Ids {
    pub fn new() -> Self {
        Self {
            project: Uuid::new_v4(),
            repository: Uuid::new_v4(),
            task: Uuid::new_v4(),
            agent: Uuid::new_v4(),
            change: Uuid::new_v4(),
        }
    }
}

pub fn at(minute: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 2, 9, 0, 0).unwrap() + Duration::minutes(minute)
}

/// One task's life: a first attempt lapses, the second proposes a change
/// that is validated, approved, and integrated.
pub fn lifecycle(ids: &Ids) -> Vec<EventEnvelope> {
    let task = TaskId(ids.task);
    let agent = AgentId(ids.agent);
    let change = ChangeId(ids.change);
    let claimed = |epoch: i64| TaskClaimed {
        task_id: task,
        agent_id: agent,
        harness: Some("claude-code".to_owned()),
        model: Some("opus".to_owned()),
        lease_epoch: epoch,
        expires_at: at(60),
        repository_id: None,
        project_id: None,
        attempt: u32::try_from(epoch).ok(),
    };
    let mut position = 0;
    let mut sequences = std::collections::HashMap::<Uuid, i64>::new();
    let mut event = |event_type: &str, kind: &str, id: Uuid, minute: i64, data: Value| {
        position += 1;
        let sequence = sequences.entry(id).or_default();
        *sequence += 1;
        EventEnvelope::new(position, event_type, kind, id, *sequence, at(minute), data)
    };
    vec![
        event(
            "io.magentos.project.created.v1",
            "project",
            ids.project,
            0,
            json!({"id": ids.project, "name": "acme"}),
        ),
        event(
            "io.magentos.repository.created.v1",
            "repository",
            ids.repository,
            1,
            json!({"id": ids.repository, "project_id": ids.project, "name": "api"}),
        ),
        event(
            "io.magentos.agent.created.v1",
            "agent",
            ids.agent,
            1,
            json!({"id": ids.agent, "project_id": ids.project, "name": "runner", "harness": "claude-code"}),
        ),
        event(
            "io.magentos.task.created.v1",
            "task",
            ids.task,
            2,
            json!({
                "id": ids.task, "repository_id": ids.repository, "priority": 1,
                "created_at": at(2), "title": "fix the build",
            }),
        ),
        event(
            TASK_CLAIMED,
            "task",
            ids.task,
            3,
            serde_json::to_value(claimed(1)).unwrap(),
        ),
        event(
            TASK_LEASE_EXPIRED,
            "task",
            ids.task,
            20,
            serde_json::to_value(TaskLeaseExpired {
                task_id: task,
                agent_id: agent,
                lease_epoch: 1,
                expired_at: at(18),
            })
            .unwrap(),
        ),
        event(
            TASK_CLAIMED,
            "task",
            ids.task,
            21,
            serde_json::to_value(claimed(2)).unwrap(),
        ),
        event(
            TASK_CHANGE_PROPOSED,
            "task",
            ids.task,
            30,
            serde_json::to_value(TaskChangeProposed {
                task_id: task,
                change_id: change,
                agent_id: agent,
                lease_epoch: 2,
                result_sha: "a".repeat(40),
            })
            .unwrap(),
        ),
        event(
            "io.magentos.change.proposed.v1",
            "change",
            ids.change,
            30,
            json!({
                "id": ids.change, "task_id": ids.task, "proposed_by": ids.agent, "lease_epoch": 2,
                "agent_harness": "claude-code", "agent_model": "opus", "status": "proposed",
            }),
        ),
        event(
            "io.magentos.change.validating.v1",
            "change",
            ids.change,
            31,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "validating"}),
        ),
        event(
            "io.magentos.change.validated.v1",
            "change",
            ids.change,
            35,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "validated"}),
        ),
        event(
            "io.magentos.change.approved.v1",
            "change",
            ids.change,
            40,
            json!({"change_id": ids.change, "task_id": ids.task}),
        ),
        event(
            "io.magentos.change.integrated.v1",
            "change",
            ids.change,
            41,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "integrated"}),
        ),
        event(
            TASK_COMPLETED,
            "task",
            ids.task,
            41,
            serde_json::to_value(TaskChangeEnded {
                change_id: change,
                task_id: task,
                status: "completed".to_owned(),
                reason: None,
                lease_epoch: Some(2),
            })
            .unwrap(),
        ),
    ]
}

/// What the agent's runner reports about the integrated attempt (lease
/// epoch 2, minutes 21 to 41), as the ingest route records it.
pub fn reports(ids: &Ids) -> Vec<Value> {
    let task = ids.task;
    vec![
        json!({"id": Uuid::new_v4(), "type": "phase", "task_id": task, "lease_epoch": 2,
               "phase": "clone", "started_at": at(21), "ended_at": at(22), "succeeded": true}),
        json!({"id": Uuid::new_v4(), "type": "phase", "task_id": task, "lease_epoch": 2,
               "phase": "harness", "started_at": at(22), "ended_at": at(28), "succeeded": true}),
        json!({"id": Uuid::new_v4(), "type": "check", "task_id": task, "lease_epoch": 2,
               "name": "test", "started_at": at(28), "ended_at": at(29), "passed": false}),
        json!({"id": Uuid::new_v4(), "type": "check", "task_id": task, "lease_epoch": 2,
               "name": "test", "started_at": at(29), "ended_at": at(30), "passed": true}),
        json!({"id": Uuid::new_v4(), "type": "usage", "task_id": task, "lease_epoch": 2,
               "model": "claude-opus-5-5", "input_tokens": 1000, "output_tokens": 200,
               "cache_read_tokens": 5000, "at": at(27)}),
    ]
}

/// Records `reports` from the fixture's agent, as the ingest route does.
pub async fn apply_reports(pipeline: &Pipeline, ids: &Ids, reports: &[Value]) {
    for report in reports {
        let event = ingest::envelope(ids.agent, serde_json::from_value(report.clone()).unwrap());
        pipeline.apply(event, Trust::Reported).await.unwrap();
    }
}

pub async fn apply(pipeline: &Pipeline, events: &[EventEnvelope]) {
    for event in events {
        pipeline
            .apply(event.clone(), Trust::Observed)
            .await
            .unwrap();
    }
}

/// Two projects, each with one task's life: a lapsed attempt, then an
/// integrated one.
pub async fn two_projects(pool: &PgPool) -> (Ids, Ids) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    magentos_analytics::pricing::install(pool).await.unwrap();
    let (first, second) = (Ids::new(), Ids::new());
    for ids in [&first, &second] {
        let events: Vec<_> = lifecycle(ids)
            .into_iter()
            .map(|mut event| {
                // Distinct ids per project: both lifecycles number from 1.
                event.id = format!("{}-{}", ids.project, event.id);
                event
            })
            .collect();
        apply(&pipeline, &events).await;
        apply_reports(&pipeline, ids, &reports(ids)).await;
    }
    (first, second)
}
