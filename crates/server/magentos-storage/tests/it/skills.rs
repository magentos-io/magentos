//! Skills against a real PostgreSQL: the catalogue, drafts and approval,
//! assignments, and what the holder of a task's lease receives.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{agent, project, store, task};
use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, OrganizationId, ProjectId, SkillAssignment, SkillScope,
    SkillStatus, TaskId,
};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

const ORGANIZATION: OrganizationId = OrganizationId(Uuid::nil());

fn body(name: &str, text: &str) -> String {
    format!("---\nname: {name}\ndescription: {text}\n---\n# {name}\n{text}\n")
}

async fn approved(store: &Store, name: &str, text: &str) -> Uuid {
    let created = store
        .create_skill(
            ORGANIZATION,
            name,
            &body(name, text),
            None,
            None,
            &format!("create-{name}"),
        )
        .await
        .unwrap();
    store
        .approve_skill(
            created.id,
            &created.content_hash,
            None,
            &format!("approve-{name}"),
        )
        .await
        .unwrap()
        .id
}

async fn claimed(store: &Store, project_id: ProjectId, key: &str) -> (TaskId, AgentPrincipal, i64) {
    let holder = agent(store, project_id, key).await;
    let task_id = task(store, project_id, key).await;
    let claim = store
        .claim_task(
            task_id,
            holder,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            &format!("claim-{key}"),
        )
        .await
        .unwrap();
    (task_id, holder, claim.lease_epoch)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_skill_is_a_draft_until_approved_and_a_change_makes_it_one_again(pool: PgPool) {
    let store = store(&pool).await;
    let created = store
        .create_skill(
            ORGANIZATION,
            "review",
            &body("review", "How."),
            None,
            None,
            "c-1",
        )
        .await
        .unwrap();
    assert_eq!(created.status, SkillStatus::Draft);
    assert_eq!(created.version, 1);
    assert_eq!(created.description, "How.");
    // A name is unique in the organisation, and a replay returns the same skill.
    assert!(matches!(
        store
            .create_skill(
                ORGANIZATION,
                "review",
                &body("review", "Other."),
                None,
                None,
                "c-2"
            )
            .await,
        Err(StorageError::NameTaken)
    ));
    let replay = store
        .create_skill(
            ORGANIZATION,
            "review",
            &body("review", "How."),
            None,
            None,
            "c-1",
        )
        .await
        .unwrap();
    assert_eq!(replay.id, created.id);

    // A person approves what they read: a stale hash is refused.
    assert!(
        store
            .approve_skill(created.id, "not-the-hash", None, "a-1")
            .await
            .is_err()
    );
    let approved = store
        .approve_skill(created.id, &created.content_hash, None, "a-2")
        .await
        .unwrap();
    assert_eq!(approved.status, SkillStatus::Approved);

    // The same body changes nothing; a new one is version 2 and a draft.
    let same = store
        .update_skill(created.id, &body("review", "How."), None, "u-1")
        .await
        .unwrap();
    assert_eq!((same.version, same.status), (1, SkillStatus::Approved));
    let changed = store
        .update_skill(created.id, &body("review", "Better."), None, "u-2")
        .await
        .unwrap();
    assert_eq!((changed.version, changed.status), (2, SkillStatus::Draft));
    assert_eq!(changed.approved_by, None);

    // The catalogue and the change log know it.
    assert_eq!(
        store.list_skills(ORGANIZATION).await.unwrap().skills.len(),
        1
    );
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM change_log WHERE table_name = 'skills'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(logged, 3, "a create, an approval, and a changed body");
    assert!(
        store
            .create_skill(ORGANIZATION, "Bad Name", &body("x", "y"), None, None, "c-3")
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_gets_approved_skills_the_most_specific_winning(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;

    let review = approved(&store, "review", "For the project.").await;
    let style = approved(&store, "style", "For the agent.").await;
    // A draft is never delivered, even when assigned.
    let draft = store
        .create_skill(
            ORGANIZATION,
            "draft-only",
            &body("draft-only", "No."),
            None,
            None,
            "c-d",
        )
        .await
        .unwrap()
        .id;
    let project_skill = SkillAssignment {
        scope: SkillScope::Project,
        scope_id: project_id.0,
    };
    for (id, assignment) in [
        (review, project_skill),
        (
            style,
            SkillAssignment {
                scope: SkillScope::Agent,
                scope_id: holder.agent_id.0,
            },
        ),
        (draft, project_skill),
    ] {
        store
            .assign_skill(id, assignment, None, &format!("assign-{id}"))
            .await
            .unwrap();
    }
    // One skill at several scopes is delivered once, at the most specific.
    let repository: Uuid = sqlx::query_scalar("SELECT repository_id FROM tasks WHERE id = $1")
        .bind(task_id.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    for assignment in [
        SkillAssignment {
            scope: SkillScope::Repository,
            scope_id: repository,
        },
        SkillAssignment {
            scope: SkillScope::Agent,
            scope_id: holder.agent_id.0,
        },
    ] {
        store
            .assign_skill(
                review,
                assignment,
                None,
                &format!("narrow-{:?}", assignment.scope),
            )
            .await
            .unwrap();
    }

    let received = store.task_skills(task_id, holder, epoch).await.unwrap();
    let names: Vec<_> = received
        .skills
        .iter()
        .map(|s| (s.name.as_str(), s.scope))
        .collect();
    assert_eq!(
        names,
        [("review", SkillScope::Agent), ("style", SkillScope::Agent)]
    );

    // Only the current holder reads them, and the handover is an event.
    assert!(store.task_skills(task_id, holder, epoch + 1).await.is_err());
    let delivered: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.skill.delivered.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(delivered, 1);
    store.task_skills(task_id, holder, epoch).await.unwrap();
    let again: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.skill.delivered.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(again, 1, "a retried read adds no event");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_assignment_names_something_of_the_organisation(pool: PgPool) {
    let store = store(&pool).await;
    let id = approved(&store, "review", "x").await;
    let nowhere = SkillAssignment {
        scope: SkillScope::Project,
        scope_id: Uuid::new_v4(),
    };
    assert!(store.assign_skill(id, nowhere, None, "a-1").await.is_err());
    let project_id = project(&store, "p").await;
    let here = SkillAssignment {
        scope: SkillScope::Project,
        scope_id: project_id.0,
    };
    store.assign_skill(id, here, None, "a-2").await.unwrap();
    assert_eq!(store.list_skill_assignments(id).await.unwrap(), [here]);
    store.unassign_skill(id, here, None, "a-3").await.unwrap();
    assert!(store.list_skill_assignments(id).await.unwrap().is_empty());
    // Deleting a skill removes it from the catalogue.
    store.delete_skill(id, None, "d-1").await.unwrap();
    assert!(matches!(
        store.get_skill(id).await,
        Err(StorageError::SkillNotFound)
    ));
}
