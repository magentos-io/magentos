//! Integration of proposed changes against a real PostgreSQL: the pull request
//! and evidence the worker records, the operator's verdicts, and how a change
//! ends and moves its task on.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentId, AgentPrincipal, ChangeId, ChangeResponse, ClaimTaskRequest, CreateProjectRequest,
    CreateRepositoryRequest, CreateTaskRequest, OrganizationId, ProjectId, ProjectOwner,
    ProposeChangeRequest, PullRequestResponse, RepositoryId, ReviewChangeRequest, TaskId,
    UpdateRepositoryRequest, ValidationError,
};
use magentos_domain::ChangeStatus;
use magentos_storage::{Ending, ObservedCheck, StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MERGE_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";

/// A task whose agent proposed [`RESULT_SHA`], with its repository.
struct Proposed {
    pool: PgPool,
    store: Store,
    repository: RepositoryId,
    project: ProjectId,
    task: TaskId,
    change: ChangeResponse,
}

impl Proposed {
    async fn new(pool: PgPool) -> Self {
        let store = Store::new(pool.clone());
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(Uuid::nil())
            .bind("test-organization")
            .execute(&pool)
            .await
            .unwrap();
        let project = store
            .create_project(
                CreateProjectRequest {
                    name: "seed".to_owned(),
                    owner: ProjectOwner::Organization(OrganizationId(Uuid::nil())),
                },
                "seed-project",
            )
            .await
            .unwrap();
        let repository = store
            .create_repository(
                CreateRepositoryRequest {
                    project_id: project.id,
                    name: "repo".to_owned(),
                    git_remote_url: "https://github.com/acme/repo.git".parse().unwrap(),
                    default_ref: None,
                    connection_id: None,
                },
                "seed-repository",
            )
            .await
            .unwrap();
        let task = store
            .create_task(
                CreateTaskRequest {
                    repository_id: repository.id,
                    title: "seed task".to_owned(),
                    base_sha: BASE_SHA.to_owned(),
                    description: None,
                    priority: None,
                    external_link: None,
                },
                "seed-task",
            )
            .await
            .unwrap();
        let agent = AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: project.id,
        };
        store
            .claim_task(
                task.id,
                agent,
                ClaimTaskRequest {
                    requested_lease_seconds: Some(60),
                },
                "claim",
            )
            .await
            .unwrap();
        let change = store
            .propose_change(
                task.id,
                agent,
                ProposeChangeRequest {
                    lease_epoch: 1,
                    result_sha: RESULT_SHA.to_owned(),
                    branch: "magentos/task".to_owned(),
                },
                "propose",
            )
            .await
            .unwrap();
        Self {
            pool,
            store,
            repository: repository.id,
            project: project.id,
            task: task.id,
            change,
        }
    }

    fn id(&self) -> ChangeId {
        self.change.id
    }

    async fn open_pull_request(&self) {
        self.store
            .record_pull_request(
                self.id(),
                &PullRequestResponse {
                    number: 7,
                    url: "https://github.com/acme/repo/pull/7".to_owned(),
                    target_branch: "main".to_owned(),
                },
            )
            .await
            .unwrap();
    }

    async fn approve(&self, key: &str) -> Result<(), StorageError> {
        self.store
            .approve_change(self.id(), ReviewChangeRequest::default(), None, None, key)
            .await
            .map(|_| ())
    }

    async fn change_status(&self) -> String {
        self.scalar("SELECT status FROM changes WHERE id = $1", self.id().0)
            .await
    }

    async fn task_status(&self) -> String {
        self.scalar("SELECT status FROM tasks WHERE id = $1", self.task.0)
            .await
    }

    async fn scalar(&self, sql: &str, id: Uuid) -> String {
        sqlx::query_scalar(sql)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }

    /// Merges queued for the worker.
    async fn queued_merges(&self) -> i64 {
        self.count(
            "SELECT count(*) FROM outbox JOIN events ON events.id = outbox.event_id
             WHERE outbox.destination = 'io.magentos.integration'
               AND events.event_type = 'io.magentos.change.approved.v1'",
        )
        .await
    }

    async fn lease_live(&self) -> bool {
        sqlx::query_scalar("SELECT expires_at > now() FROM leases WHERE resource_id = $1")
            .bind(self.task.0)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn check(name: &str, status: &'static str, conclusion: Option<&'static str>) -> ObservedCheck {
    ObservedCheck {
        name: name.to_owned(),
        commit_sha: RESULT_SHA.to_owned(),
        app_slug: Some("github-actions".to_owned()),
        status,
        conclusion,
        completed_at: None,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pull_request_then_passing_checks_validate_the_change(pool: PgPool) {
    let fixture = Proposed::new(pool).await;

    fixture.open_pull_request().await;
    assert_eq!(fixture.change_status().await, "validating");

    let running = fixture
        .store
        .record_checks(fixture.id(), &[check("test", "in_progress", None)], false)
        .await
        .unwrap();
    assert_eq!(running.status, ChangeStatus::Validating);

    let passed = fixture
        .store
        .record_checks(
            fixture.id(),
            &[check("test", "completed", Some("success"))],
            true,
        )
        .await
        .unwrap();

    assert_eq!(passed.status, ChangeStatus::Validated);
    assert_eq!((passed.approvals, passed.required_approvals), (0, 1));
    assert!(!passed.may_merge(), "one approval is required by default");
    let integration = fixture
        .store
        .change_integration(fixture.id(), None)
        .await
        .unwrap();
    assert_eq!(integration.status, "validated");
    assert_eq!(integration.pull_request.unwrap().number, 7);
    assert_eq!(integration.checks.len(), 1);
    assert_eq!(integration.checks[0].conclusion.as_deref(), Some("success"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn observing_the_same_checks_again_writes_nothing(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    fixture.open_pull_request().await;
    let checks = [check("test", "in_progress", None)];
    fixture
        .store
        .record_checks(fixture.id(), &checks, false)
        .await
        .unwrap();
    let logged = fixture.count("SELECT count(*) FROM change_log").await;

    fixture.open_pull_request().await;
    fixture
        .store
        .record_checks(fixture.id(), &checks, false)
        .await
        .unwrap();

    assert_eq!(
        fixture.count("SELECT count(*) FROM change_log").await,
        logged
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn approving_a_validated_change_queues_its_merge(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    fixture.open_pull_request().await;
    fixture
        .store
        .record_checks(fixture.id(), &[], true)
        .await
        .unwrap();

    fixture.approve("approve-1").await.unwrap();
    // A repeated key replays the verdict without counting it twice.
    fixture.approve("approve-1").await.unwrap();

    assert_eq!(fixture.queued_merges().await, 1);
    let integration = fixture
        .store
        .change_integration(fixture.id(), None)
        .await
        .unwrap();
    assert_eq!(integration.reviews.len(), 1);
    assert_eq!(integration.reviews[0].verdict, "approved");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approval_given_during_validation_lets_the_checks_merge(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    fixture.open_pull_request().await;

    fixture.approve("approve-1").await.unwrap();
    assert_eq!(
        fixture.queued_merges().await,
        0,
        "nothing to merge before the evidence passes"
    );
    let standing = fixture
        .store
        .record_checks(fixture.id(), &[], true)
        .await
        .unwrap();

    assert!(
        standing.may_merge(),
        "the worker merges on this observation"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_integrated_change_completes_its_task_once(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    fixture.open_pull_request().await;
    fixture
        .store
        .record_checks(fixture.id(), &[], true)
        .await
        .unwrap();
    let ending = Ending::Integrated {
        merge_sha: MERGE_SHA.to_ascii_uppercase(),
    };

    assert!(
        fixture
            .store
            .end_change(fixture.id(), &ending)
            .await
            .unwrap()
    );
    assert!(
        !fixture
            .store
            .end_change(fixture.id(), &ending)
            .await
            .unwrap(),
        "a redelivered outcome changes nothing"
    );

    assert_eq!(fixture.change_status().await, "integrated");
    assert_eq!(fixture.task_status().await, "completed");
    assert!(!fixture.lease_live().await);
    let integration = fixture
        .store
        .change_integration(fixture.id(), None)
        .await
        .unwrap();
    assert_eq!(integration.merge_sha.as_deref(), Some(MERGE_SHA));
    assert_eq!(
        fixture
            .count("SELECT count(*) FROM events WHERE event_type = 'io.magentos.task.completed.v1'")
            .await,
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_validated_change_can_be_integrated(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    fixture.open_pull_request().await;

    let result = fixture
        .store
        .end_change(
            fixture.id(),
            &Ending::Integrated {
                merge_sha: MERGE_SHA.to_owned(),
            },
        )
        .await;

    assert!(matches!(result, Err(StorageError::InvalidTaskState(_))));
    assert_eq!(fixture.change_status().await, "validating");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rejected_change_sends_its_task_back_while_attempts_remain(pool: PgPool) {
    let fixture = Proposed::new(pool).await;

    fixture
        .store
        .reject_change(
            fixture.id(),
            ReviewChangeRequest {
                note: Some("it deletes the tests".to_owned()),
            },
            None,
            None,
            "reject-1",
        )
        .await
        .unwrap();

    assert_eq!(fixture.change_status().await, "rejected");
    assert_eq!(fixture.task_status().await, "ready");
    assert!(!fixture.lease_live().await, "the next attempt claims anew");
    let integration = fixture
        .store
        .change_integration(fixture.id(), None)
        .await
        .unwrap();
    assert_eq!(integration.reviews[0].verdict, "rejected");
    assert_eq!(
        integration.reviews[0].note.as_deref(),
        Some("it deletes the tests")
    );
    assert!(matches!(
        fixture.approve("approve-late").await,
        Err(StorageError::ChangeNotOpen)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stale_change_fails_a_task_without_attempts_left(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    sqlx::query("UPDATE tasks SET max_attempts = attempts WHERE id = $1")
        .bind(fixture.task.0)
        .execute(&fixture.pool)
        .await
        .unwrap();

    fixture
        .store
        .end_change(
            fixture.id(),
            &Ending::Stale {
                reason: "the branch moved".to_owned(),
            },
        )
        .await
        .unwrap();

    assert_eq!(fixture.change_status().await, "stale");
    assert_eq!(fixture.task_status().await, "failed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_change_of_another_project_is_not_found(pool: PgPool) {
    let fixture = Proposed::new(pool).await;
    let elsewhere = Some(ProjectId(Uuid::new_v4()));

    let read = fixture
        .store
        .change_integration(fixture.id(), elsewhere)
        .await;
    let approved = fixture
        .store
        .approve_change(
            fixture.id(),
            ReviewChangeRequest::default(),
            None,
            elsewhere,
            "approve-elsewhere",
        )
        .await;

    assert!(matches!(read, Err(StorageError::ChangeNotFound)));
    assert!(matches!(approved, Err(StorageError::ChangeNotFound)));
    assert!(
        fixture
            .store
            .change_integration(fixture.id(), Some(fixture.project))
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_repository_without_required_approvals_merges_on_its_evidence(pool: PgPool) {
    let fixture = Proposed::new(pool).await;

    let repository = fixture
        .store
        .update_repository(
            fixture.repository,
            UpdateRepositoryRequest {
                required_approvals: Some(0),
                merge_method: Some("squash".to_owned()),
                ..UpdateRepositoryRequest::default()
            },
            None,
            "policy",
        )
        .await
        .unwrap();
    fixture.open_pull_request().await;
    let standing = fixture
        .store
        .record_checks(fixture.id(), &[], true)
        .await
        .unwrap();

    assert_eq!(repository.required_approvals, 0);
    assert_eq!(repository.merge_method, "squash");
    assert!(standing.may_merge());
    let target = fixture
        .store
        .integration_target(fixture.id())
        .await
        .unwrap();
    assert_eq!(target.merge_method, "squash");
    assert_eq!(target.target_branch(), "main");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unknown_merge_method_is_refused(pool: PgPool) {
    let fixture = Proposed::new(pool).await;

    let result = fixture
        .store
        .update_repository(
            fixture.repository,
            UpdateRepositoryRequest {
                merge_method: Some("fast-forward".to_owned()),
                ..UpdateRepositoryRequest::default()
            },
            None,
            "policy",
        )
        .await;

    assert!(matches!(
        result,
        Err(StorageError::InvalidRequest(
            ValidationError::InvalidMergeMethod
        ))
    ));
}
