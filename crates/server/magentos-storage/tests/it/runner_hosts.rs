//! Runner hosts: registration by an agent, ownership, idempotency, the change
//! log, and the schema's checks.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use std::collections::BTreeMap;

use common::{agent, project, store};
use magentos_contracts::{
    CreateProjectRequest, OrganizationId, ProjectOwner, RegisterRunnerHostRequest,
    ReportAvailabilityRequest, RunnerHostId, RunnerHostOwner, SlotReport,
};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

fn report(memory: &str) -> RegisterRunnerHostRequest {
    RegisterRunnerHostRequest {
        name: "build-1".to_owned(),
        hardware: BTreeMap::from([("arch".to_owned(), "arm64".to_owned())]),
        capacity: BTreeMap::from([
            ("cpu".to_owned(), "8".to_owned()),
            ("memory".to_owned(), memory.to_owned()),
        ]),
        software: BTreeMap::new(),
        offer: Default::default(),
        public_key: None,
    }
}

async fn host_changes(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM change_log WHERE table_name = 'runner_hosts'")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A project of another organization.
async fn foreign_project(pool: &PgPool, store: &Store) -> magentos_contracts::ProjectId {
    let organization = Uuid::new_v4();
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'other')")
        .bind(organization)
        .execute(pool)
        .await
        .unwrap();
    store
        .create_project(
            CreateProjectRequest {
                name: "foreign".to_owned(),
                owner: ProjectOwner::Organization(OrganizationId(organization)),
            },
            "project-foreign",
        )
        .await
        .unwrap()
        .id
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn agents_of_one_owner_share_a_host_across_projects(pool: PgPool) {
    let store = store(&pool).await;
    let first = agent(&store, project(&store, "app").await, "claude-1").await;
    let second = agent(&store, project(&store, "web").await, "codex-1").await;
    let host = RunnerHostId(Uuid::new_v4());

    let registered = store
        .register_runner_host(first, host, report("16gb"), "host-1")
        .await
        .unwrap();
    assert_eq!(
        registered.owner,
        RunnerHostOwner::Organization(OrganizationId(Uuid::nil()))
    );
    assert_eq!(registered.agents, vec![first.agent_id]);
    assert_eq!(registered.capacity["memory"], "16gb");

    let joined = store
        .register_runner_host(second, host, report("32gb"), "host-2")
        .await
        .unwrap();
    assert_eq!(joined.agents.len(), 2, "both agents run on the host");
    assert_eq!(joined.capacity["memory"], "32gb", "the latest report holds");
    assert_eq!(joined.registered_at, registered.registered_at);

    let agents = store.list_agents(first.project_id).await.unwrap();
    assert_eq!(agents[0].host_id, Some(host));
    assert_eq!(
        store.list_runner_hosts().await.unwrap(),
        vec![joined.clone()]
    );
    assert_eq!(store.get_runner_host(host).await.unwrap(), joined);

    // A new host takes the agent away from the first one.
    let other = RunnerHostId(Uuid::new_v4());
    store
        .register_runner_host(first, other, report("8gb"), "host-3")
        .await
        .unwrap();
    assert_eq!(
        store.get_runner_host(host).await.unwrap().agents,
        vec![second.agent_id]
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_cannot_join_another_owners_host(pool: PgPool) {
    let store = store(&pool).await;
    let ours = agent(&store, project(&store, "app").await, "claude-1").await;
    let theirs = agent(&store, foreign_project(&pool, &store).await, "intruder").await;
    let host = RunnerHostId(Uuid::new_v4());
    store
        .register_runner_host(ours, host, report("16gb"), "host-1")
        .await
        .unwrap();

    let refused = store
        .register_runner_host(theirs, host, report("1gb"), "host-2")
        .await;
    assert!(matches!(
        refused,
        Err(StorageError::RunnerHostOwnedElsewhere)
    ));
    let host = store.get_runner_host(host).await.unwrap();
    assert_eq!(host.capacity["memory"], "16gb", "nothing changed");
    assert_eq!(host.agents, vec![ours.agent_id]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_registration_replays_and_logs_only_what_changed(pool: PgPool) {
    let store = store(&pool).await;
    let agent = agent(&store, project(&store, "app").await, "claude-1").await;
    let host = RunnerHostId(Uuid::new_v4());

    let first = store
        .register_runner_host(agent, host, report("16gb"), "host-1")
        .await
        .unwrap();
    let logged = host_changes(&pool).await;
    assert_eq!(logged, 1);
    let replayed = store
        .register_runner_host(agent, host, report("16gb"), "host-1")
        .await
        .unwrap();
    assert_eq!(replayed, first, "a replay returns the first outcome");
    assert!(matches!(
        store
            .register_runner_host(agent, host, report("32gb"), "host-1")
            .await,
        Err(StorageError::IdempotencyKeyReused)
    ));

    // A later run reporting the same facts moves only `reported_at`, which
    // the change log leaves out.
    let later = store
        .register_runner_host(agent, host, report("16gb"), "host-2")
        .await
        .unwrap();
    assert!(later.reported_at >= first.reported_at);
    assert_eq!(host_changes(&pool).await, logged);
    store
        .register_runner_host(agent, host, report("32gb"), "host-3")
        .await
        .unwrap();
    assert_eq!(host_changes(&pool).await, logged + 1);

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.runner_host.registered.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 3, "one per registration, none per replay");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_invalid_registration_or_unknown_host_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let agent = agent(&store, project(&store, "app").await, "claude-1").await;
    let invalid = RegisterRunnerHostRequest {
        name: String::new(),
        ..report("16gb")
    };
    assert!(matches!(
        store
            .register_runner_host(agent, RunnerHostId(Uuid::new_v4()), invalid, "host-1")
            .await,
        Err(StorageError::InvalidRequest(_))
    ));
    assert!(matches!(
        store.get_runner_host(RunnerHostId(Uuid::new_v4())).await,
        Err(StorageError::RunnerHostNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_schema_refuses_a_host_without_one_owner_or_with_bad_facts(pool: PgPool) {
    common::organization(&pool).await;
    let insert = |owners: (Option<Uuid>, Option<Uuid>), name: &'static str, facts: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO runner_hosts (id, organization_id, user_id, name, hardware)
                 VALUES ($1, $2, $3, $4, $5::jsonb)",
            )
            .bind(Uuid::new_v4())
            .bind(owners.0)
            .bind(owners.1)
            .bind(name)
            .bind(facts)
            .execute(&pool)
            .await
        }
    };
    let organization = Some(Uuid::nil());
    insert((organization, None), "ok", "{}").await.unwrap();
    for (owners, name, facts, constraint) in [
        ((None, None), "h", "{}", "runner_hosts_owner_check"),
        ((organization, None), " ", "{}", "runner_hosts_name_check"),
        (
            (organization, None),
            "h",
            "[]",
            "runner_hosts_hardware_check",
        ),
    ] {
        let error = insert(owners, name, facts).await.unwrap_err();
        let database = error.as_database_error().unwrap();
        assert_eq!(database.constraint(), Some(constraint));
    }
}

fn slots(agents: &[&magentos_contracts::AgentPrincipal]) -> ReportAvailabilityRequest {
    ReportAvailabilityRequest {
        load: Default::default(),
        slots: agents
            .iter()
            .map(|agent| SlotReport {
                agent_id: agent.agent_id,
                task_id: None,
                busy_until: None,
            })
            .collect(),
        free_capacity: BTreeMap::from([("memory".to_owned(), "16gb".to_owned())]),
        warm_repositories: Vec::new(),
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_host_reports_its_availability_and_only_changes_are_events(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let first = agent(&store, project, "claude-1").await;
    let second = agent(&store, project, "claude-2").await;
    let elsewhere = agent(&store, project, "elsewhere").await;
    let host = RunnerHostId(Uuid::new_v4());
    for agent in [first, second] {
        store
            .register_runner_host(
                agent,
                host,
                report("16gb"),
                &format!("host-{}", agent.agent_id.0),
            )
            .await
            .unwrap();
    }
    let events = || {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM events
                 WHERE event_type = 'io.magentos.runner_host.availability_reported.v1'",
            )
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    let reported = store
        .report_runner_host_availability(first, host, slots(&[&first, &second]), "a-1")
        .await
        .unwrap();
    assert_eq!(
        store.get_runner_host(host).await.unwrap().availability,
        Some(reported.clone())
    );
    let replayed = store
        .report_runner_host_availability(first, host, slots(&[&first, &second]), "a-1")
        .await
        .unwrap();
    assert_eq!(replayed, reported);
    let again = store
        .report_runner_host_availability(second, host, slots(&[&first, &second]), "a-2")
        .await
        .unwrap();
    assert!(again.reported_at >= reported.reported_at);
    assert_eq!(events().await, 1, "the same report again is no event");
    store
        .report_runner_host_availability(first, host, slots(&[&first]), "a-3")
        .await
        .unwrap();
    assert_eq!(events().await, 2);

    for (caller, report) in [
        (elsewhere, slots(&[&elsewhere])),
        (first, slots(&[&first, &elsewhere])),
    ] {
        assert!(matches!(
            store
                .report_runner_host_availability(caller, host, report, &Uuid::new_v4().to_string())
                .await,
            Err(StorageError::NotOnRunnerHost)
        ));
    }

    // Three missed reports and it counts as absent.
    sqlx::query("UPDATE runner_host_availability SET reported_at = now() - interval '91 seconds'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.get_runner_host(host).await.unwrap().availability,
        None
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_placement_policy_is_versioned_replayed_and_logged(pool: PgPool) {
    use magentos_contracts::{PlacementPolicy, PlacementStrategy, ProjectId};
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    assert_eq!(
        store.get_placement_policy(project).await.unwrap().version,
        0
    );

    let pack = PlacementPolicy {
        strategy: PlacementStrategy::Pack,
        ..PlacementPolicy::default()
    };
    let first = store
        .set_placement_policy(project, pack.clone(), None, "p-1")
        .await
        .unwrap();
    assert_eq!(first.version, 1);
    assert_eq!(
        store
            .set_placement_policy(project, pack.clone(), None, "p-1")
            .await
            .unwrap(),
        first,
        "a replay"
    );
    assert!(matches!(
        store
            .set_placement_policy(project, PlacementPolicy::default(), None, "p-1")
            .await,
        Err(StorageError::IdempotencyKeyReused)
    ));
    assert_eq!(
        store
            .set_placement_policy(project, pack, None, "p-2")
            .await
            .unwrap()
            .version,
        1,
        "the same policy adds no version"
    );
    let spread = store
        .set_placement_policy(project, PlacementPolicy::default(), None, "p-3")
        .await
        .unwrap();
    assert_eq!(spread.version, 2);
    assert_eq!(store.get_placement_policy(project).await.unwrap(), spread);
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE table_name = 'placement_policies'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 2);
    assert!(matches!(
        store
            .set_placement_policy(
                project,
                PlacementPolicy {
                    exploration: 0.9,
                    ..PlacementPolicy::default()
                },
                None,
                "p-4"
            )
            .await,
        Err(StorageError::InvalidRequest(_))
    ));
    assert!(matches!(
        store.get_placement_policy(ProjectId(Uuid::new_v4())).await,
        Err(StorageError::ProjectNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_host_keeps_the_offer_its_runner_reports(pool: PgPool) {
    use magentos_contracts::RunnerOffer;
    let store = store(&pool).await;
    let agent = agent(&store, project(&store, "app").await, "claude-1").await;
    let offer = RunnerOffer {
        min_priority: Some(10),
        warm_only: true,
        max_wait_seconds: Some(120),
        ..RunnerOffer::default()
    };
    let host = store
        .register_runner_host(
            agent,
            RunnerHostId(Uuid::new_v4()),
            RegisterRunnerHostRequest {
                offer: offer.clone(),
                ..report("16gb")
            },
            "host",
        )
        .await
        .unwrap();
    assert_eq!(host.offer, offer);
}
