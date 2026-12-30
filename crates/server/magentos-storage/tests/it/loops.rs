//! Loops against a real PostgreSQL: the claim pins the loop of the attempt,
//! the selection and policy choose it, and people control the attempt in
//! flight.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use common::{agent, project, store, task};
use magentos_contracts::{
    ClaimTaskRequest, ControlCommand, ControlRequest, DocumentKind, DocumentStatus, Principal,
    SaveDocumentRequest, ScopeRef, SetDocumentStatusRequest, TaskId,
};
use magentos_storage::{StorageError, Store};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn publish(store: &Store, name: &str, scope: ScopeRef, document: Value) -> i64 {
    let saved = store
        .save_document(
            &Principal::Operator,
            DocumentKind::Loop,
            name,
            SaveDocumentRequest {
                scope,
                document,
                expected_revision: None,
                enforced: None,
                reason: None,
            },
            &format!("save-{}", Uuid::new_v4()),
        )
        .await
        .unwrap();
    store
        .set_document_status(
            &Principal::Operator,
            DocumentKind::Loop,
            name,
            SetDocumentStatusRequest {
                scope,
                status: DocumentStatus::Approved,
                revision: saved.revision,
            },
            &format!("approve-{}", Uuid::new_v4()),
        )
        .await
        .unwrap();
    saved.revision
}

fn gated() -> Value {
    json!({"modules": [
        {"id": "work", "kind": "harness"},
        {"id": "verify", "kind": "checks", "gate": "approval",
         "on_failure": {"action": "back", "to": "work", "max": 1}}
    ]})
}

async fn repository_of(store: &Store, task: TaskId) -> ScopeRef {
    let detail = store.get_task(task, None).await.unwrap();
    ScopeRef::repository(detail.repository.id.0)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_attempt_keeps_the_loop_it_started_with(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let task = task(&store, project, "one").await;
    let scope = repository_of(&store, task).await;
    let first = publish(&store, "standard", scope, gated()).await;

    let pinned = store.pin_loop(task, 1, &[], 0).await.unwrap();
    assert_eq!(pinned.name, "standard");
    assert_eq!(pinned.revision, first);
    assert_eq!(pinned.document, gated());

    // Editing the document does not change the attempt in flight, and asking
    // again returns what was pinned.
    let second = publish(
        &store,
        "standard",
        scope,
        json!({"modules": [{"id": "work", "kind": "harness"}]}),
    )
    .await;
    assert!(second > first);
    assert_eq!(store.pin_loop(task, 1, &[], 0).await.unwrap(), pinned);
    // The next attempt gets the new one.
    let next = store.pin_loop(task, 2, &[], 0).await.unwrap();
    assert_eq!(next.revision, second);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn without_documents_the_built_in_standard_loop_is_pinned(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let task = task(&store, project, "one").await;
    let pinned = store.pin_loop(task, 1, &[], 0).await.unwrap();
    assert_eq!((pinned.name.as_str(), pinned.revision), ("standard", 0));
    assert!(pinned.scope.is_none());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_selection_picks_by_tag_and_policy_pins(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let task = task(&store, project, "one").await;
    let scope = repository_of(&store, task).await;
    publish(&store, "careful", scope, gated()).await;
    publish(
        &store,
        "selection",
        scope,
        json!({"rules": [{"when": {"min_priority": -1000}, "loop": "careful",
                          "reason": "everything is careful here"}]}),
    )
    .await;
    let chosen = store.pin_loop(task, 1, &[], 0).await.unwrap();
    assert_eq!(chosen.name, "careful");
    assert_eq!(chosen.reasons, ["everything is careful here"]);

    publish(
        &store,
        "selection",
        scope,
        json!({"pin": "standard", "rules": [{"loop": "careful"}]}),
    )
    .await;
    let pinned = store.pin_loop(task, 2, &[], 0).await.unwrap();
    assert_eq!(pinned.name, "standard");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn people_control_the_attempt_in_flight(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let holder = agent(&store, project, "holder").await;
    let task = task(&store, project, "one").await;
    let scope = repository_of(&store, task).await;
    publish(&store, "standard", scope, gated()).await;
    let lease = store
        .claim_task(task, holder, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();
    let epoch = lease.lease_epoch;
    store.pin_loop(task, epoch, &[], 0).await.unwrap();
    let control = |command, key: &str| {
        let store = store.clone();
        let key = key.to_owned();
        async move {
            store
                .control_attempt(
                    task,
                    ControlRequest {
                        lease_epoch: epoch,
                        command,
                    },
                    None,
                    &key,
                )
                .await
        }
    };

    let paused = control(ControlCommand::Pause, "pause").await.unwrap();
    assert!(paused.paused);
    // A replay with the same key is the same outcome, not a second command.
    assert_eq!(
        control(ControlCommand::Pause, "pause").await.unwrap(),
        paused
    );
    let resumed = control(ControlCommand::Resume, "resume").await.unwrap();
    assert!(!resumed.paused);
    assert!(resumed.revision > paused.revision);

    let approved = control(
        ControlCommand::Approve {
            module: "verify".to_owned(),
        },
        "approve",
    )
    .await
    .unwrap();
    assert_eq!(approved.approved, ["verify"]);
    // A module the loop does not have is refused.
    assert!(matches!(
        control(
            ControlCommand::Approve {
                module: "nowhere".to_owned()
            },
            "nowhere"
        )
        .await,
        Err(StorageError::DocumentRefused(_))
    ));
    // An edit may not open a gate.
    let open = json!({"modules": [
        {"id": "work", "kind": "harness"}, {"id": "verify", "kind": "checks"}
    ]});
    assert!(matches!(
        control(ControlCommand::EditLoop { document: open }, "open").await,
        Err(StorageError::DocumentRefused(_))
    ));
    let keeps = json!({"modules": [
        {"id": "work", "kind": "harness"},
        {"id": "verify", "kind": "checks", "gate": "approval"},
        {"id": "again", "kind": "harness"}
    ]});
    let edited = control(
        ControlCommand::EditLoop {
            document: keeps.clone(),
        },
        "edit",
    )
    .await
    .unwrap();
    assert_eq!(edited.edited_loop, Some(keeps));

    // What was decided reaches the agent's signals.
    let signals = store.agent_signals(holder).await.unwrap();
    assert_eq!(signals.controls.len(), 1);
    assert_eq!(signals.controls[0].revision, edited.revision);

    // A command for another epoch is refused.
    let stale = store
        .control_attempt(
            task,
            ControlRequest {
                lease_epoch: epoch + 1,
                command: ControlCommand::Pause,
            },
            None,
            "stale",
        )
        .await;
    assert!(stale.is_err());
}
