//! Grants, agents' requests, and the delegation setting against a real
//! PostgreSQL: what they allow, what they refuse, and that a retry replays.

mod common;

use common::{agent, project, repository, store};
use magentos_contracts::{
    AccessScope, CapabilityRequest, DelegationSetting, GrantRequest, GrantSubject, ParamValue,
    Params, Principal, RequestAnswer, RequestStatus, ScopeRef, UserId, UserPrincipal,
    access_capability,
};
use magentos_storage::StorageError;
use sqlx::PgPool;
use uuid::Uuid;

fn hosts(names: &[&str]) -> Params {
    Params::with(
        "hosts",
        ParamValue::Set(names.iter().map(|name| (*name).to_owned()).collect()),
    )
}

fn member() -> Principal {
    Principal::User(UserPrincipal {
        user_id: UserId(Uuid::new_v4()),
        admin: false,
    })
}

fn network_grant(subject: GrantSubject, scope: ScopeRef) -> GrantRequest {
    GrantRequest {
        subject,
        capability: access_capability::EXEC_NETWORK.to_owned(),
        params: hosts(&["pypi.org"]),
        scope,
        ttl_seconds: Some(600),
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_scope_chain_runs_from_the_deployment_down_to_the_repository(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let repository = repository(&store, project, "a").await;

    let chain = store
        .scope_chain(ScopeRef::repository(repository.0))
        .await
        .unwrap();

    assert_eq!(
        chain.0,
        [
            ScopeRef::DEPLOYMENT,
            ScopeRef::organization(Uuid::nil()),
            ScopeRef::project(project.0),
            ScopeRef::repository(repository.0),
        ]
    );
    assert!(matches!(
        store.scope_chain(ScopeRef::project(Uuid::new_v4())).await,
        Err(StorageError::ProjectNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_operator_grants_the_network_to_an_agent_and_revokes_it(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let agent = agent(&store, project, "a").await;
    let who = Principal::Agent(agent);
    let scope = ScopeRef::project(project.0);
    let ask = |names: &[&str]| {
        let store = store.clone();
        let who = who;
        let params = hosts(names);
        async move {
            store
                .decide_access(
                    &who,
                    access_capability::EXEC_NETWORK,
                    &params,
                    scope,
                    false,
                    false,
                )
                .await
                .unwrap()
        }
    };

    assert!(!ask(&["pypi.org"]).await.allowed, "no network by default");

    let grant = store
        .grant_access(
            &Principal::Operator,
            network_grant(GrantSubject::Agent(agent.agent_id), scope),
            "g-1",
        )
        .await
        .unwrap();
    let replay = store
        .grant_access(
            &Principal::Operator,
            network_grant(GrantSubject::Agent(agent.agent_id), scope),
            "g-1",
        )
        .await
        .unwrap();
    assert_eq!(replay.id, grant.id, "a retry replays the grant");
    assert!(ask(&["pypi.org"]).await.allowed);
    assert!(
        !ask(&["pypi.org", "evil.example"]).await.allowed,
        "wider than the grant"
    );
    assert_eq!(
        store
            .list_grants(Some(GrantSubject::Agent(agent.agent_id)))
            .await
            .unwrap()
            .len(),
        1
    );

    store
        .revoke_grant(&Principal::Operator, grant.id, "r-1")
        .await
        .unwrap();
    assert!(
        !ask(&["pypi.org"]).await.allowed,
        "a revoke applies at once"
    );
    assert!(store.list_grants(None).await.unwrap().is_empty());
    assert!(matches!(
        store
            .revoke_grant(&Principal::Operator, grant.id, "r-2")
            .await,
        Err(StorageError::GrantNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_an_administrator_grants_and_never_beyond_an_agents_project(pool: PgPool) {
    let store = store(&pool).await;
    let (one, two) = (project(&store, "one").await, project(&store, "two").await);
    let agent_one = agent(&store, one, "a").await;
    let request = network_grant(
        GrantSubject::Agent(agent_one.agent_id),
        ScopeRef::project(one.0),
    );

    assert!(matches!(
        store.grant_access(&member(), request.clone(), "m").await,
        Err(StorageError::AccessForbidden(_))
    ));
    assert!(matches!(
        store
            .grant_access(&Principal::Agent(agent_one), request, "a")
            .await,
        Err(StorageError::AccessForbidden(_))
    ));
    let elsewhere = network_grant(
        GrantSubject::Agent(agent_one.agent_id),
        ScopeRef::project(two.0),
    );
    assert!(matches!(
        store
            .grant_access(&Principal::Operator, elsewhere, "e")
            .await,
        Err(StorageError::AccessForbidden(_))
    ));
    let mut shell = network_grant(
        GrantSubject::Agent(agent_one.agent_id),
        ScopeRef::DEPLOYMENT,
    );
    shell.capability = "io.magentos.shell.use".to_owned();
    shell.params = Params::none();
    assert!(
        store
            .grant_access(&Principal::Operator, shell, "s")
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_asks_a_person_answers_and_the_grant_ends(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let agent = agent(&store, project, "a").await;
    let who = Principal::Agent(agent);
    let scope = ScopeRef::project(project.0);
    let ask = CapabilityRequest {
        capability: access_capability::EXEC_NETWORK.to_owned(),
        params: hosts(&["pypi.org"]),
        reason: "pip install".to_owned(),
        task_id: None,
        scope: None,
    };

    assert!(
        matches!(
            store.request_access(&who, ask.clone(), "q-0").await,
            Err(StorageError::AccessForbidden(_))
        ),
        "requests are off until a scope turns them on"
    );

    let (settings, enabled) = store.delegation_at(scope).await.unwrap();
    assert!(settings.is_empty() && !enabled);
    store
        .set_delegation(
            &Principal::Operator,
            DelegationSetting {
                scope: ScopeRef::DEPLOYMENT,
                enabled: true,
            },
            "d-1",
        )
        .await
        .unwrap();
    assert!(store.delegation_at(scope).await.unwrap().1);

    let made = store
        .request_access(&who, ask.clone(), "q-1")
        .await
        .unwrap();
    assert_eq!(made.status, RequestStatus::Pending);
    assert_eq!(made.scope, scope);
    assert_eq!(
        store
            .request_access(&who, ask.clone(), "q-1")
            .await
            .unwrap()
            .id,
        made.id
    );
    assert_eq!(
        store
            .list_requests(Some(RequestStatus::Pending), None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        matches!(
            store
                .answer_request(&who, made.id, RequestAnswer::Deny, "a-0")
                .await,
            Err(StorageError::AccessForbidden(_))
        ),
        "an agent never answers"
    );

    let answered = store
        .answer_request(
            &Principal::Operator,
            made.id,
            RequestAnswer::Approve {
                ttl_seconds: Some(300),
            },
            "a-1",
        )
        .await
        .unwrap();
    assert_eq!(answered.status, RequestStatus::Approved);
    let grant_id = answered.grant_id.unwrap();
    let grants = store
        .list_grants(Some(GrantSubject::Agent(agent.agent_id)))
        .await
        .unwrap();
    assert_eq!(grants[0].id, grant_id);
    assert!(grants[0].expires_at.is_some());
    assert!(
        store
            .decide_access(
                &who,
                access_capability::EXEC_NETWORK,
                &hosts(&["pypi.org"]),
                scope,
                false,
                false
            )
            .await
            .unwrap()
            .allowed
    );
    assert!(
        matches!(
            store
                .answer_request(&Principal::Operator, made.id, RequestAnswer::Deny, "a-2")
                .await,
            Err(StorageError::AccessConflict(_))
        ),
        "an answered request is settled"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_project_can_turn_requests_off_and_an_agent_has_a_cap_on_waiting_ones(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let agent = agent(&store, project, "a").await;
    let who = Principal::Agent(agent);
    let scope = ScopeRef::project(project.0);
    store
        .set_delegation(
            &Principal::Operator,
            DelegationSetting {
                scope: ScopeRef::DEPLOYMENT,
                enabled: true,
            },
            "d-on",
        )
        .await
        .unwrap();
    let ask = |reason: &str| CapabilityRequest {
        capability: access_capability::EXEC_NETWORK.to_owned(),
        params: hosts(&["pypi.org"]),
        reason: reason.to_owned(),
        task_id: None,
        scope: None,
    };
    for index in 0..5 {
        store
            .request_access(&who, ask(&format!("r{index}")), &format!("q-{index}"))
            .await
            .unwrap();
    }

    assert!(matches!(
        store.request_access(&who, ask("one too many"), "q-5").await,
        Err(StorageError::AccessConflict(_))
    ));

    store
        .set_delegation(
            &Principal::Operator,
            DelegationSetting {
                scope,
                enabled: false,
            },
            "d-off",
        )
        .await
        .unwrap();
    assert!(!store.delegation_at(scope).await.unwrap().1);
    assert!(matches!(
        store
            .set_delegation(
                &member(),
                DelegationSetting {
                    scope,
                    enabled: true
                },
                "d-m"
            )
            .await,
        Err(StorageError::AccessForbidden(_))
    ));
    assert_eq!(AccessScope::Project, scope.scope);
}
