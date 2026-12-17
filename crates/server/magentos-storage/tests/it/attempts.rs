//! Live attempts: who may report, repeats, the size limit, ownership, and
//! retention.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use std::time::Duration;

use chrono::Utc;
use common::{agent, project, store, task, user};
use magentos_contracts::{
    ActivityReport, ClaimTaskRequest, LivePhase, MAX_OUTPUT_LINE_BYTES, MessageState, OutputLine,
    OutputSource, ReleaseTaskRequest, ReportAttemptRequest, SendMessageRequest, capability,
};
use magentos_domain::authorization::{AgentReach, Grants, Reach};
use magentos_storage::StorageError;
use sqlx::PgPool;

const HOUR: Duration = Duration::from_secs(3600);

fn everywhere() -> AgentReach {
    AgentReach {
        shared: Reach::Everywhere,
        own: Vec::new(),
        others: Reach::Everywhere,
    }
}

fn report(epoch: i64, lines: impl IntoIterator<Item = (i64, String)>) -> ReportAttemptRequest {
    ReportAttemptRequest {
        lease_epoch: epoch,
        activity: ActivityReport {
            phase: LivePhase::Harness,
            round: 0,
            input_tokens: 10,
            output_tokens: 2,
        },
        lines: lines
            .into_iter()
            .map(|(seq, text)| OutputLine {
                seq,
                source: OutputSource::Harness,
                text,
                at: Utc::now(),
            })
            .collect(),
        delivered: Vec::new(),
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_holder_of_the_current_lease_reports(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let holder = agent(&store, project, "holder").await;
    let other = agent(&store, project, "other").await;
    let task = task(&store, project, "one").await;
    let lease = store
        .claim_task(task, holder, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();

    let line = |seq: i64| (seq, format!("line {seq}"));
    store
        .report_attempt(holder, task, &report(lease.lease_epoch, [line(1), line(2)]))
        .await
        .unwrap();
    // A repeated batch adds only what is new.
    store
        .report_attempt(holder, task, &report(lease.lease_epoch, [line(2), line(3)]))
        .await
        .unwrap();
    let page = store
        .list_attempt_output(task, lease.lease_epoch, 1, 10)
        .await
        .unwrap();
    assert_eq!(
        page.lines.iter().map(|line| line.seq).collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(page.next, 3);

    assert!(matches!(
        store
            .report_attempt(other, task, &report(lease.lease_epoch, []))
            .await,
        Err(StorageError::LeaseNotHeld)
    ));
    assert!(matches!(
        store
            .report_attempt(holder, task, &report(lease.lease_epoch + 1, []))
            .await,
        Err(StorageError::StaleLeaseEpoch)
    ));

    // The last lines may follow the end of the lease, but not for long.
    store
        .release_task(
            task,
            holder,
            ReleaseTaskRequest {
                lease_epoch: lease.lease_epoch,
            },
            "release",
        )
        .await
        .unwrap();
    store
        .report_attempt(holder, task, &report(lease.lease_epoch, [line(4)]))
        .await
        .unwrap();
    sqlx::query("UPDATE leases SET expires_at = now() - interval '2 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store
            .report_attempt(holder, task, &report(lease.lease_epoch, [line(5)]))
            .await,
        Err(StorageError::LeaseExpired)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn output_is_limited_owned_and_pruned(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let holder = agent(&store, project, "holder").await;
    let task = task(&store, project, "one").await;
    let lease = store
        .claim_task(task, holder, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();
    store
        .report_attempt(
            holder,
            task,
            &report(lease.lease_epoch, [(1, "a".to_owned())]),
        )
        .await
        .unwrap();
    sqlx::query("UPDATE attempt_activity SET output_bytes = 10 * 1024 * 1024 - 1")
        .execute(&pool)
        .await
        .unwrap();

    let answer = store
        .report_attempt(
            holder,
            task,
            &report(lease.lease_epoch, [(2, "a".repeat(MAX_OUTPUT_LINE_BYTES))]),
        )
        .await
        .unwrap();
    assert!(answer.truncated);

    let live = store.list_live_attempts(&everywhere(), HOUR).await.unwrap();
    assert_eq!(live.len(), 1);
    assert!(live[0].truncated);
    assert_eq!(live[0].project_id, project);

    // The project belongs to an organization, so no user owns it.
    let someone = user(&store, "someone").await;
    let reach = Grants::person(false, store.held_grants(someone.id).await.unwrap())
        .agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY);
    assert!(reach.shared.is_nowhere());
    assert!(
        store
            .list_live_attempts(&reach, HOUR)
            .await
            .unwrap()
            .is_empty()
    );

    assert_eq!(store.prune_attempts(HOUR).await.unwrap(), 0);
    assert_eq!(store.prune_attempts(Duration::ZERO).await.unwrap(), 1);
    assert!(
        store
            .list_live_attempts(&everywhere(), HOUR)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_message_waits_for_the_runner_and_is_delivered_once(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let holder = agent(&store, project, "holder").await;
    let task = task(&store, project, "one").await;
    let lease = store
        .claim_task(task, holder, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();
    let message = |epoch| SendMessageRequest {
        lease_epoch: epoch,
        body: "use the other branch".to_owned(),
    };

    assert!(matches!(
        store
            .send_attempt_message(task, message(lease.lease_epoch + 1), None, "stale")
            .await,
        Err(StorageError::StaleLeaseEpoch)
    ));
    let sent = store
        .send_attempt_message(task, message(lease.lease_epoch), None, "send")
        .await
        .unwrap();
    let replay = store
        .send_attempt_message(task, message(lease.lease_epoch), None, "send")
        .await
        .unwrap();
    assert_eq!(replay, sent);
    assert_eq!(sent.state, MessageState::Queued);
    let signals = store.agent_signals(holder).await.unwrap();
    assert_eq!(signals.messages.len(), 1);
    assert_eq!(signals.held.len(), 1);

    let mut delivery = report(lease.lease_epoch, []);
    delivery.delivered = vec![sent.id];
    store.report_attempt(holder, task, &delivery).await.unwrap();
    store.report_attempt(holder, task, &delivery).await.unwrap();

    assert!(
        store
            .agent_signals(holder)
            .await
            .unwrap()
            .messages
            .is_empty()
    );
    let listed = store.list_attempt_messages(task).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, MessageState::Delivered);
}
