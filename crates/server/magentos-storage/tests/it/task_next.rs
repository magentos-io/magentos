//! `tasks/next` against a real PostgreSQL: the server picks the eligible task
//! with the highest priority, then the oldest, and concurrent agents never get
//! the same one.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::collections::HashSet;

use crate::common;

use common::{agent, store};
use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, CreateTaskRequest, NextTaskRequest, ProjectId,
    RegisterRunnerHostRequest, ReleaseTaskRequest, RepositoryId, RunnerHostId, RunnerOffer, TagKey,
    TagTarget, TaskId,
};
use magentos_domain::{HostFacts, Offer, TaskStatus, requirements_met};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

/// A project with one repository.
async fn project(store: &Store, name: &str) -> (ProjectId, RepositoryId) {
    let project_id = common::project(store, name).await;
    (
        project_id,
        common::repository(store, project_id, name).await,
    )
}

async fn task(store: &Store, repository_id: RepositoryId, key: &str, priority: i32) -> TaskId {
    store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                assigned_agent_id: None,
                repository_id,
                title: format!("task {key}"),
                base_sha: "a".repeat(40),
                description: None,
                priority: Some(priority),
                external_link: None,
                environment: None,
            },
            &format!("task-{key}"),
        )
        .await
        .unwrap()
        .id
}

async fn tag(store: &Store, target: TagTarget, key: &str, value: &str) {
    store
        .set_tag(
            target,
            TagKey::new(key).unwrap(),
            value.to_owned(),
            None,
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
}

/// Asks for the next task under `key` and returns the one claimed.
async fn next(store: &Store, agent: AgentPrincipal, key: &str) -> Option<TaskId> {
    store
        .next_task(agent, NextTaskRequest::default(), key)
        .await
        .unwrap()
        .claimed
        .map(|claimed| claimed.lease.task_id)
}

async fn set(pool: &PgPool, assignment: &str, task: TaskId) {
    sqlx::query(&format!("UPDATE tasks SET {assignment} WHERE id = $1"))
        .bind(task.0)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_highest_priority_goes_first_then_the_oldest(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let low = task(&store, repository, "low", 0).await;
    let newer = task(&store, repository, "newer", 10).await;
    let older = task(&store, repository, "older", 10).await;
    set(&pool, "created_at = now() - interval '1 hour'", older).await;
    let runner = agent(&store, project, "runner").await;

    assert_eq!(next(&store, runner, "1").await, Some(older));
    assert_eq!(next(&store, runner, "2").await, Some(newer));
    assert_eq!(next(&store, runner, "3").await, Some(low));
    assert_eq!(next(&store, runner, "4").await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_claim_returns_the_lease_and_the_task_detail(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let id = task(&store, repository, "one", 0).await;
    let runner = agent(&store, project, "runner").await;

    let claimed = store
        .next_task(
            runner,
            NextTaskRequest {
                requested_lease_seconds: Some(120),
                ..NextTaskRequest::default()
            },
            "next",
        )
        .await
        .unwrap()
        .claimed
        .unwrap();

    assert_eq!(claimed.lease.task_id, id);
    assert_eq!(claimed.lease.lease_epoch, 1);
    assert_eq!(claimed.task.task.id, id);
    assert_eq!(claimed.task.task.status, "claimed");
    assert_eq!(claimed.task.task.attempts, 1);
    assert_eq!(claimed.task.lease.unwrap().holder_id, runner.agent_id);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_waiting_on_a_prerequisite_is_skipped_until_it_completed(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let schema = task(&store, repository, "schema", 0).await;
    let api = task(&store, repository, "api", 10).await;
    store
        .add_dependency(api, schema, None, "depend")
        .await
        .unwrap();
    let runner = agent(&store, project, "runner").await;

    assert_eq!(next(&store, runner, "1").await, Some(schema));
    assert_eq!(next(&store, runner, "2").await, None);

    set(&pool, "status = 'completed'", schema).await;
    assert_eq!(next(&store, runner, "3").await, Some(api));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn exhausted_leased_and_foreign_tasks_are_skipped(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (_, foreign_repository) = self::project(&store, "other").await;
    let exhausted = task(&store, repository, "exhausted", 30).await;
    set(&pool, "attempts = max_attempts", exhausted).await;
    task(&store, foreign_repository, "foreign", 20).await;
    let leased = task(&store, repository, "leased", 10).await;
    let first = agent(&store, project, "first").await;
    let second = agent(&store, project, "second").await;
    store
        .claim_task(leased, first, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();

    assert_eq!(next(&store, second, "next").await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_filter_skips_the_tasks_of_other_repositories(pool: PgPool) {
    let store = store(&pool).await;
    let (project, app) = project(&store, "acme").await;
    let docs = common::repository(&store, project, "docs").await;
    let urgent_docs = task(&store, docs, "urgent-docs", 50).await;
    let app_task = task(&store, app, "app", 0).await;
    let runner = agent(&store, project, "runner").await;
    let next_in = async |repository_id, key: &str| {
        store
            .next_task(
                runner,
                NextTaskRequest {
                    repository_id: Some(repository_id),
                    ..NextTaskRequest::default()
                },
                key,
            )
            .await
            .unwrap()
            .claimed
            .map(|claimed| claimed.lease.task_id)
    };

    assert_eq!(next_in(app, "app-1").await, Some(app_task));
    assert_eq!(next_in(app, "app-2").await, None);
    // The docs task outranks the app task but was never offered for `app`.
    assert_eq!(next_in(docs, "docs-1").await, Some(urgent_docs));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_whose_lease_expired_is_taken_with_the_next_epoch(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let id = task(&store, repository, "one", 0).await;
    let first = agent(&store, project, "first").await;
    let second = agent(&store, project, "second").await;
    assert_eq!(next(&store, first, "first").await, Some(id));
    sqlx::query(
        "UPDATE leases SET expires_at = now() - interval '1 second' WHERE resource_id = $1",
    )
    .bind(id.0)
    .execute(&pool)
    .await
    .unwrap();

    let claimed = store
        .next_task(second, NextTaskRequest::default(), "second")
        .await
        .unwrap()
        .claimed
        .unwrap();

    assert_eq!(claimed.lease.task_id, id);
    assert_eq!(claimed.lease.lease_epoch, 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn requirement_tags_must_be_met_by_the_agent_tags(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let rust = task(&store, repository, "rust", 10).await;
    tag(&store, TagTarget::Task(rust), "requires.lang", "rust").await;
    let gpu = task(&store, repository, "gpu", 5).await;
    tag(&store, TagTarget::Task(gpu), "requires.gpu", "").await;
    let plain = task(&store, repository, "plain", 0).await;
    tag(&store, TagTarget::Task(plain), "team", "core").await;
    let go = agent(&store, project, "go").await;
    tag(&store, TagTarget::Agent(go.agent_id), "requires.lang", "go").await;
    let rustacean = agent(&store, project, "rustacean").await;
    tag(
        &store,
        TagTarget::Agent(rustacean.agent_id),
        "requires.lang",
        "rust",
    )
    .await;
    tag(
        &store,
        TagTarget::Agent(rustacean.agent_id),
        "requires.gpu",
        "a100",
    )
    .await;

    assert_eq!(next(&store, go, "go-1").await, Some(plain));
    assert_eq!(next(&store, go, "go-2").await, None);
    assert_eq!(next(&store, rustacean, "rust-1").await, Some(rust));
    assert_eq!(next(&store, rustacean, "rust-2").await, Some(gpu));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_empty_answer_is_stored_and_replayed(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let runner = agent(&store, project, "runner").await;

    assert_eq!(next(&store, runner, "next").await, None);
    task(&store, repository, "late", 0).await;

    assert_eq!(next(&store, runner, "next").await, None, "replayed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_replay_returns_the_same_task_and_another_body_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let first = task(&store, repository, "first", 10).await;
    task(&store, repository, "second", 0).await;
    let runner = agent(&store, project, "runner").await;

    let original = store
        .next_task(runner, NextTaskRequest::default(), "next")
        .await
        .unwrap()
        .claimed
        .unwrap();
    let replay = store
        .next_task(runner, NextTaskRequest::default(), "next")
        .await
        .unwrap()
        .claimed
        .unwrap();
    let reused = store
        .next_task(
            runner,
            NextTaskRequest {
                requested_lease_seconds: Some(60),
                ..NextTaskRequest::default()
            },
            "next",
        )
        .await;

    assert_eq!(original.lease.task_id, first);
    assert_eq!(replay.lease.task_id, first);
    assert_eq!(replay.lease.lease_epoch, original.lease.lease_epoch);
    assert_eq!(replay.task.task.attempts, 1, "the replay claimed nothing");
    assert!(matches!(reused, Err(StorageError::IdempotencyKeyReused)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_zero_lease_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let (project, _) = project(&store, "acme").await;
    let runner = agent(&store, project, "runner").await;

    let result = store
        .next_task(
            runner,
            NextTaskRequest {
                requested_lease_seconds: Some(0),
                ..NextTaskRequest::default()
            },
            "next",
        )
        .await;

    assert!(matches!(result, Err(StorageError::InvalidLeaseDuration)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn concurrent_agents_never_get_the_same_task(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let mut tasks = HashSet::new();
    for index in 0..5 {
        tasks.insert(task(&store, repository, &index.to_string(), index % 2).await);
    }
    let mut runners = Vec::new();
    for index in 0..8 {
        runners.push(agent(&store, project, &format!("runner-{index}")).await);
    }

    let handles: Vec<_> = runners
        .into_iter()
        .enumerate()
        .map(|(index, runner)| {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .next_task(runner, NextTaskRequest::default(), &format!("next-{index}"))
                    .await
            })
        })
        .collect();
    let mut claimed = Vec::new();
    for handle in handles {
        let response = handle.await.unwrap().expect("no pick fails");
        claimed.extend(response.claimed.map(|claimed| claimed.lease.task_id));
    }

    assert_eq!(claimed.len(), tasks.len(), "every task went out");
    assert_eq!(claimed.into_iter().collect::<HashSet<_>>(), tasks);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn concurrent_agents_get_only_the_prerequisite(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let prerequisite = task(&store, repository, "b", 0).await;
    let dependent = task(&store, repository, "a", 10).await;
    store
        .add_dependency(dependent, prerequisite, None, "depend")
        .await
        .unwrap();
    let runners = [
        agent(&store, project, "one").await,
        agent(&store, project, "two").await,
    ];

    let handles: Vec<_> = runners
        .into_iter()
        .enumerate()
        .map(|(index, runner)| {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .next_task(runner, NextTaskRequest::default(), &format!("next-{index}"))
                    .await
            })
        })
        .collect();
    let mut claimed = Vec::new();
    for handle in handles {
        let response = handle.await.unwrap().expect("no pick fails");
        claimed.extend(response.claimed.map(|claimed| claimed.lease.task_id));
    }

    assert_eq!(claimed, vec![prerequisite]);
}

/// One seeded task of the matrix: what it is, and what the domain says.
struct Case {
    id: TaskId,
    priority: i32,
    age_minutes: i32,
    eligible: bool,
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_pick_agrees_with_the_domain_rules(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let runner = agent(&store, project, "runner").await;
    let other = agent(&store, project, "other").await;
    let agent_tags = [("requires.lang", "rust"), ("requires.gpu", "")];
    for (key, value) in agent_tags {
        tag(&store, TagTarget::Agent(runner.agent_id), key, value).await;
    }
    let done = task(&store, repository, "done", 0).await;
    set(&pool, "status = 'completed'", done).await;
    let open = task(&store, repository, "open", 0).await;
    set(&pool, "status = 'blocked'", open).await;

    let statuses = ["ready", "claimed", "blocked", "failed"];
    let leases = ["none", "live", "expired"];
    let prerequisites = [None, Some(done), Some(open)];
    let requirements: [&[(&str, &str)]; 4] = [
        &[],
        &[("requires.lang", "rust")],
        &[("requires.lang", "go")],
        &[("requires.gpu", ""), ("team", "core")],
    ];
    let mut cases = Vec::new();
    let mut index = 0;
    for status in statuses {
        for lease in leases {
            for prerequisite in prerequisites {
                for tags in requirements {
                    index += 1;
                    let exhausted = index % 5 == 0;
                    let priority = index % 3;
                    let age_minutes = index * 7 % 11;
                    let id = task(&store, repository, &format!("case-{index}"), priority).await;
                    if lease != "none" {
                        store
                            .claim_task(
                                id,
                                other,
                                ClaimTaskRequest::default(),
                                &format!("lease-{index}"),
                            )
                            .await
                            .unwrap();
                    }
                    if lease == "expired" {
                        sqlx::query(
                            "UPDATE leases SET expires_at = now() - interval '1 second'
                             WHERE resource_id = $1",
                        )
                        .bind(id.0)
                        .execute(&pool)
                        .await
                        .unwrap();
                    }
                    set(
                        &pool,
                        &format!(
                            "status = '{status}',
                             created_at = now() - interval '{age_minutes} minutes',
                             attempts = {}",
                            if exhausted { 3 } else { 0 }
                        ),
                        id,
                    )
                    .await;
                    if let Some(prerequisite) = prerequisite {
                        store
                            .add_dependency(id, prerequisite, None, &format!("depend-{index}"))
                            .await
                            .unwrap();
                    }
                    for (key, value) in tags {
                        tag(&store, TagTarget::Task(id), key, value).await;
                    }
                    let eligible = TaskStatus::parse(status).unwrap().can_claim()
                        && lease != "live"
                        && prerequisite != Some(open)
                        && !exhausted
                        && requirements_met(
                            tags,
                            &Offer::new(&agent_tags, &HostFacts::default(), &Default::default()),
                        );
                    cases.push(Case {
                        id,
                        priority,
                        age_minutes,
                        eligible,
                    });
                }
            }
        }
    }
    let mut expected: Vec<&Case> = cases.iter().filter(|case| case.eligible).collect();
    expected.sort_by_key(|case| {
        (
            std::cmp::Reverse(case.priority),
            std::cmp::Reverse(case.age_minutes),
        )
    });

    let mut picked = Vec::new();
    while let Some(id) = next(&store, runner, &format!("drain-{}", picked.len())).await {
        picked.push(id);
    }

    assert!(!expected.is_empty());
    assert_eq!(
        picked.iter().collect::<HashSet<_>>(),
        expected.iter().map(|case| &case.id).collect::<HashSet<_>>(),
        "the SQL picks exactly the tasks the domain calls eligible"
    );
    let order: Vec<_> = picked
        .iter()
        .map(|id| {
            let case = cases.iter().find(|case| case.id == *id).unwrap();
            (
                std::cmp::Reverse(case.priority),
                std::cmp::Reverse(case.age_minutes),
            )
        })
        .collect();
    assert!(order.is_sorted(), "highest priority, then oldest");
}

/// Registers `agent` on host `host` with `memory` and an L4 GPU.
async fn on_host(store: &Store, agent: AgentPrincipal, host: Uuid, memory: &str) {
    store
        .register_runner_host(
            agent,
            RunnerHostId(host),
            RegisterRunnerHostRequest {
                name: "host".to_owned(),
                hardware: [("gpu".to_owned(), "nvidia-l4".to_owned())].into(),
                capacity: [("memory".to_owned(), memory.to_owned())].into(),
                software: [("rust".to_owned(), "1.90".to_owned())].into(),
                offer: Default::default(),
                public_key: None,
            },
            &format!("host-{}", agent.agent_id.0),
        )
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn typed_requirements_are_met_by_the_host_and_agent_tags(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let old_rust = task(&store, repository, "old-rust", 10).await;
    tag(
        &store,
        TagTarget::Task(old_rust),
        "io.magentos.task.requires.software.rust",
        ">=2",
    )
    .await;
    let gpu = task(&store, repository, "gpu", 5).await;
    tag(
        &store,
        TagTarget::Task(gpu),
        "io.magentos.task.requires.hardware.gpu",
        "in:nvidia-l4|nvidia-a100",
    )
    .await;
    let team = task(&store, repository, "team", 1).await;
    tag(
        &store,
        TagTarget::Task(team),
        "io.magentos.task.requires.label.team",
        "core",
    )
    .await;

    let bare = agent(&store, project, "bare").await;
    assert_eq!(next(&store, bare, "bare-1").await, None, "no host, no GPU");
    let hosted = agent(&store, project, "hosted").await;
    on_host(&store, hosted, Uuid::new_v4(), "16gib").await;
    assert_eq!(next(&store, hosted, "hosted-1").await, Some(gpu));
    assert_eq!(
        next(&store, hosted, "hosted-2").await,
        None,
        "rust 1.90 < 2"
    );
    tag(
        &store,
        TagTarget::Agent(bare.agent_id),
        "io.magentos.agent.label.team",
        "core",
    )
    .await;
    assert_eq!(next(&store, bare, "bare-2").await, Some(team));

    let detail = store.get_task(gpu, None).await.unwrap();
    assert_eq!(
        detail.requirements,
        [(
            "io.magentos.task.requires.hardware.gpu".to_owned(),
            "in:nvidia-l4|nvidia-a100".to_owned()
        )]
        .into(),
        "the detail carries the requirements, and no other tag"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn capacity_is_counted_once_per_host_across_projects(pool: PgPool) {
    let store = store(&pool).await;
    let (first_project, first_repository) = project(&store, "app").await;
    let (second_project, second_repository) = project(&store, "web").await;
    let memory = "io.magentos.task.requires.capacity.memory";
    let first_task = task(&store, first_repository, "first", 0).await;
    tag(&store, TagTarget::Task(first_task), memory, "6gib").await;
    let second_task = task(&store, second_repository, "second", 0).await;
    tag(&store, TagTarget::Task(second_task), memory, "6gib").await;
    let huge = task(&store, second_repository, "huge", 0).await;
    tag(&store, TagTarget::Task(huge), memory, "8gb").await;

    let host = Uuid::new_v4();
    let first = agent(&store, first_project, "first").await;
    let second = agent(&store, second_project, "second").await;
    on_host(&store, first, host, "8gib").await;
    on_host(&store, second, host, "8gib").await;
    let small = agent(&store, second_project, "small").await;
    on_host(&store, small, Uuid::new_v4(), "4gib").await;

    assert_eq!(
        next(&store, small, "small-1").await,
        None,
        "8gb never fits 4gib"
    );
    assert_eq!(next(&store, first, "first-1").await, Some(first_task));
    assert_eq!(
        next(&store, second, "second-1").await,
        None,
        "two 6gib tasks never share an 8gib host"
    );

    // Once the first task's lease ends, its memory is free again.
    store
        .release_task(
            first_task,
            first,
            ReleaseTaskRequest { lease_epoch: 1 },
            "release",
        )
        .await
        .unwrap();
    assert_eq!(next(&store, second, "second-2").await, Some(second_task));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn picks_on_one_host_never_share_its_capacity(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let host = Uuid::new_v4();
    let mut agents = Vec::new();
    for index in 0..4 {
        let task = task(&store, repository, &format!("t{index}"), 0).await;
        tag(
            &store,
            TagTarget::Task(task),
            "io.magentos.task.requires.capacity.memory",
            "3gib",
        )
        .await;
        let agent = agent(&store, project, &format!("a{index}")).await;
        on_host(&store, agent, host, "8gib").await;
        agents.push(agent);
    }
    let mut picks = tokio::task::JoinSet::new();
    for (index, agent) in agents.into_iter().enumerate() {
        let store = store.clone();
        picks.spawn(async move { next(&store, agent, &format!("race-{index}")).await });
    }
    let claimed = picks.join_all().await;
    assert_eq!(
        claimed.iter().flatten().count(),
        2,
        "8gib holds two 3gib tasks, whatever the order: {claimed:?}"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_reservation_goes_to_its_agent_first_and_to_no_other_until_it_lapses(pool: PgPool) {
    use magentos_contracts::PlacementCost;
    use magentos_storage::NewReservation;
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let urgent = task(&store, repository, "urgent", 10).await;
    let routine = task(&store, repository, "routine", 0).await;
    let (first, second) = (
        agent(&store, project, "first").await,
        agent(&store, project, "second").await,
    );
    let reserve = |task: TaskId, agent: AgentPrincipal| NewReservation {
        task,
        agent: agent.agent_id,
        host: None,
        cost: PlacementCost::default(),
    };
    let ttl = chrono::Duration::seconds(60);
    assert_eq!(
        store
            .replace_reservations(project, 0, &[reserve(urgent, second)], ttl)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .replace_reservations(project, 0, &[reserve(urgent, second)], ttl)
            .await
            .unwrap(),
        0,
        "a kept reservation is only renewed"
    );
    let detail = store.get_task(urgent, None).await.unwrap();
    assert_eq!(detail.reservation.unwrap().agent_id, second.agent_id);

    // `first` skips the task reserved for `second`, though it ranks higher.
    assert_eq!(next(&store, first, "1").await, Some(routine));
    // A reservation for a lower-ranked task still comes first.
    let later = task(&store, repository, "later", -5).await;
    let top = task(&store, repository, "top", 50).await;
    store
        .replace_reservations(
            project,
            0,
            &[reserve(urgent, second), reserve(later, second)],
            ttl,
        )
        .await
        .unwrap();
    assert_eq!(next(&store, second, "2").await, Some(urgent));
    assert_eq!(next(&store, second, "3").await, Some(later));
    assert!(
        store
            .get_task(urgent, None)
            .await
            .unwrap()
            .reservation
            .is_none(),
        "the claim ended it"
    );
    assert_eq!(next(&store, second, "4").await, Some(top));

    // A lapsed reservation binds no one.
    let lapsed = task(&store, repository, "lapsed", 0).await;
    store
        .replace_reservations(project, 0, &[reserve(lapsed, second)], ttl)
        .await
        .unwrap();
    assert_eq!(next(&store, first, "5").await, None);
    sqlx::query("UPDATE task_reservations SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(next(&store, first, "6").await, Some(lapsed));

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.task.reserved.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 3, "made or moved, never renewed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_planner_sees_ready_tasks_slots_and_shared_host_capacity(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (other, other_repository) = self::project(&store, "other").await;
    let ready = task(&store, repository, "ready", 3).await;
    let held = task(&store, repository, "held", 1).await;
    let elsewhere = task(&store, other_repository, "elsewhere", 0).await;
    tag(
        &store,
        TagTarget::Task(elsewhere),
        "io.magentos.task.requires.capacity.memory",
        "6gib",
    )
    .await;
    let host = Uuid::new_v4();
    let (busy, idle, neighbour) = (
        agent(&store, project, "busy").await,
        agent(&store, project, "idle").await,
        agent(&store, other, "neighbour").await,
    );
    for agent in [busy, idle, neighbour] {
        on_host(&store, agent, host, "16gib").await;
    }
    store
        .claim_task(
            held,
            busy,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim-held",
        )
        .await
        .unwrap();
    store
        .claim_task(
            elsewhere,
            neighbour,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim-elsewhere",
        )
        .await
        .unwrap();

    let facts = store.placement_facts(project).await.unwrap();
    assert_eq!(facts.policy.version, 0);
    assert_eq!(
        facts.tasks.iter().map(|task| task.id).collect::<Vec<_>>(),
        [ready]
    );
    assert_eq!(facts.agents.len(), 2, "the project's agents only");
    let busy_facts = facts
        .agents
        .iter()
        .find(|a| a.agent == busy.agent_id)
        .unwrap();
    assert_eq!(busy_facts.busy.unwrap().task, held);
    assert!(busy_facts.busy.unwrap().acquired_at.is_some());
    assert_eq!(facts.hosts.len(), 1, "both on one host");
    let shared = &facts.hosts[0];
    assert_eq!(
        shared.in_use["memory"],
        magentos_contracts::Quantity::parse("6gib").unwrap(),
        "the other project's task holds the host's memory too"
    );
    assert!((shared.load - 2.0 / 3.0).abs() < 1e-9, "{}", shared.load);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proxied_only_pick_skips_repositories_the_proxy_cannot_serve(pool: PgPool) {
    let store = store(&pool).await;
    let (project, unconnected) = project(&store, "acme").await;
    let connected = common::repository(&store, project, "connected").await;
    let over_ssh = common::repository(&store, project, "ssh").await;
    let connection = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO connections (id, organization_id, provider, auth_method, name, status)
         VALUES ($1, $2, 'github', 'public', 'github', 'active')",
    )
    .bind(connection)
    .bind(Uuid::nil())
    .execute(&pool)
    .await
    .unwrap();
    for repository in [connected, over_ssh] {
        sqlx::query("UPDATE repositories SET connection_id = $2 WHERE id = $1")
            .bind(repository.0)
            .bind(connection)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE repositories SET git_remote_url = 'git@host:a/b.git' WHERE id = $1")
        .bind(over_ssh.0)
        .execute(&pool)
        .await
        .unwrap();
    task(&store, unconnected, "unconnected", 30).await;
    task(&store, over_ssh, "over-ssh", 20).await;
    let served = task(&store, connected, "served", 0).await;
    let runner = agent(&store, project, "runner").await;
    let proxied = async |key: &str| {
        store
            .next_task(
                runner,
                NextTaskRequest {
                    proxied_repositories_only: true,
                    ..NextTaskRequest::default()
                },
                key,
            )
            .await
            .unwrap()
            .claimed
            .map(|claimed| claimed.lease.task_id)
    };

    assert_eq!(proxied("1").await, Some(served));
    assert_eq!(proxied("2").await, None);
    assert!(
        next(&store, runner, "3").await.is_some(),
        "others claim any"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_host_only_pulls_the_repositories_it_offers_to_take(pool: PgPool) {
    let store = store(&pool).await;
    let (project, app) = project(&store, "acme").await;
    let docs = common::repository(&store, project, "docs").await;
    task(&store, docs, "docs", 50).await;
    let app_task = task(&store, app, "app", 0).await;
    let runner = agent(&store, project, "runner").await;
    store
        .register_runner_host(
            runner,
            RunnerHostId(Uuid::new_v4()),
            RegisterRunnerHostRequest {
                name: "host".to_owned(),
                hardware: Default::default(),
                capacity: Default::default(),
                software: Default::default(),
                offer: RunnerOffer {
                    repositories: vec![app],
                    ..RunnerOffer::default()
                },
                public_key: None,
            },
            "host",
        )
        .await
        .unwrap();

    assert_eq!(next(&store, runner, "1").await, Some(app_task));
    assert_eq!(next(&store, runner, "2").await, None);
}

async fn assigned(
    store: &Store,
    repository_id: RepositoryId,
    key: &str,
    agent: AgentPrincipal,
) -> Result<TaskId, StorageError> {
    store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                repository_id,
                title: format!("task {key}"),
                base_sha: "a".repeat(40),
                description: Some("Asked from the console".to_owned()),
                priority: None,
                external_link: None,
                assigned_agent_id: Some(agent.agent_id),
                environment: None,
            },
            &format!("task-{key}"),
        )
        .await
        .map(|task| task.id)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_assigned_task_goes_to_its_agent_first_and_to_no_other(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (first, second) = (
        agent(&store, project, "first").await,
        agent(&store, project, "second").await,
    );
    let urgent = task(&store, repository, "urgent", 50).await;
    let asked = assigned(&store, repository, "asked", second).await.unwrap();

    let detail = store.get_task(asked, None).await.unwrap();
    assert_eq!(detail.task.assigned_agent_id, Some(second.agent_id));
    let error = store
        .claim_task(asked, first, ClaimTaskRequest::default(), "claim-first")
        .await
        .unwrap_err();
    assert!(
        matches!(error, StorageError::TaskAssignedElsewhere),
        "{error:?}"
    );

    // Before a more urgent task for its agent; never for another.
    assert_eq!(next(&store, second, "1").await, Some(asked));
    assert_eq!(next(&store, first, "2").await, Some(urgent));
    assert_eq!(next(&store, first, "3").await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_assigned_task_waits_for_its_agent_after_a_release(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (first, second) = (
        agent(&store, project, "first").await,
        agent(&store, project, "second").await,
    );
    let asked = assigned(&store, repository, "asked", second).await.unwrap();
    let lease = store
        .claim_task(asked, second, ClaimTaskRequest::default(), "claim")
        .await
        .unwrap();
    store
        .release_task(
            asked,
            second,
            ReleaseTaskRequest {
                lease_epoch: lease.lease_epoch,
            },
            "release",
        )
        .await
        .unwrap();

    assert_eq!(next(&store, first, "1").await, None);
    assert_eq!(next(&store, second, "2").await, Some(asked));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_is_assigned_only_to_an_enabled_agent_of_its_project(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (other_project, _) = self::project(&store, "other").await;
    let foreign = agent(&store, other_project, "foreign").await;
    let disabled = agent(&store, project, "disabled").await;
    store
        .disable_agent(disabled.agent_id, None, "disable")
        .await
        .unwrap();

    for (key, agent) in [("foreign", foreign), ("disabled", disabled)] {
        let error = assigned(&store, repository, key, agent).await.unwrap_err();
        assert!(
            matches!(error, StorageError::AgentNotAssignable),
            "{error:?}"
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_assignment_is_replayed_and_wakes_only_its_agent(pool: PgPool) {
    let store = store(&pool).await;
    let (project, repository) = project(&store, "acme").await;
    let (first, second) = (
        agent(&store, project, "first").await,
        agent(&store, project, "second").await,
    );
    let before_first = store.agent_signals(first).await.unwrap().ready_revision;
    let before_second = store.agent_signals(second).await.unwrap().ready_revision;

    let asked = assigned(&store, repository, "asked", second).await.unwrap();
    let replayed = assigned(&store, repository, "asked", second).await.unwrap();
    assert_eq!(asked, replayed);
    let error = assigned(&store, repository, "asked", first)
        .await
        .unwrap_err();
    assert!(
        matches!(error, StorageError::IdempotencyKeyReused),
        "{error:?}"
    );

    assert_eq!(
        store.agent_signals(first).await.unwrap().ready_revision,
        before_first
    );
    assert_ne!(
        store.agent_signals(second).await.unwrap().ready_revision,
        before_second
    );
    let changed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log
         WHERE table_name = 'tasks' AND change_kind = 'insert'
           AND after_state->>'assigned_agent_id' = $1",
    )
    .bind(second.agent_id.0.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(changed, 1);
}
