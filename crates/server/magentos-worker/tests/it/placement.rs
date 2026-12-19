//! A planner round against a real PostgreSQL: the ready task is reserved for
//! the idle slot, and `task_next` honours the reservation.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use magentos_contracts::{ClaimTaskRequest, CreateTaskRequest, NextTaskRequest, TaskId};
use magentos_worker::placement::plan_round;
use sqlx::PgPool;

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_round_reserves_the_ready_task_for_the_idle_slot(pool: PgPool) {
    let store = common::store(&pool).await;
    let project = common::project(&store, "acme").await;
    let repository = common::repository(&store, project, "api").await;
    let create = |title: &str| CreateTaskRequest {
        parent_task_id: None,
        kind: None,
        assigned_agent_id: None,
        repository_id: repository,
        title: title.to_owned(),
        base_sha: common::BASE_SHA.to_owned(),
        description: None,
        priority: None,
        external_link: None,
        environment: None,
    };
    let running = store
        .create_task(create("running"), "t-1")
        .await
        .unwrap()
        .id;
    let busy = common::agent(&store, project, "busy").await;
    store
        .claim_task(
            running,
            busy,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim",
        )
        .await
        .unwrap();
    let idle = common::agent(&store, project, "idle").await;
    let ready = store.create_task(create("ready"), "t-2").await.unwrap().id;

    plan_round(&store, None, 1).await;
    let reservation = store
        .get_task(ready, None)
        .await
        .unwrap()
        .reservation
        .expect("reserved");
    assert_eq!(reservation.agent_id, idle.agent_id);
    assert_eq!(reservation.policy_version, 0);

    // A second round keeps it as it is.
    plan_round(&store, None, 2).await;
    let again = store
        .get_task(ready, None)
        .await
        .unwrap()
        .reservation
        .unwrap();
    assert_eq!(again.reserved_at, reservation.reserved_at);

    let next = |agent, key: &'static str| {
        let store = store.clone();
        async move {
            store
                .next_task(agent, NextTaskRequest::default(), key)
                .await
                .unwrap()
                .claimed
                .map(|claimed| claimed.lease.task_id)
        }
    };
    let third = common::agent(&store, project, "third").await;
    assert_eq!(
        next(third, "n-1").await,
        None::<TaskId>,
        "reserved for another"
    );
    assert_eq!(next(idle, "n-2").await, Some(ready));
}
