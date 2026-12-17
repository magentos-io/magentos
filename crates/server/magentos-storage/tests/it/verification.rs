//! Verification settings against a real PostgreSQL: versions, replay, the
//! tightening of inherited scopes, and what they refuse.

use crate::common;

use common::{project, repository, store};
use magentos_contracts::{GuardrailScope, VerificationSettings};
use sqlx::PgPool;

fn asks(agent_reviewers: u8, quorum: u8, human_approvals: u8, tests: bool) -> VerificationSettings {
    VerificationSettings {
        agent_reviewers,
        quorum,
        human_approvals,
        tests,
        container_required: false,
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn settings_are_versioned_and_replayed(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let scope = GuardrailScope::Project;

    let empty = store
        .get_verification_settings(scope, project.0)
        .await
        .unwrap();
    assert_eq!(empty.version, 0);
    assert_eq!(empty.settings, VerificationSettings::default());

    let first = store
        .set_verification_settings(scope, project.0, asks(2, 2, 0, true), None, "v-1")
        .await
        .unwrap();
    assert_eq!(first.version, 1);
    let replay = store
        .set_verification_settings(scope, project.0, asks(2, 2, 0, true), None, "v-1")
        .await
        .unwrap();
    assert_eq!(replay, first);
    let same = store
        .set_verification_settings(scope, project.0, asks(2, 2, 0, true), None, "v-2")
        .await
        .unwrap();
    assert_eq!(same.version, 1, "the same settings add no version");
    let changed = store
        .set_verification_settings(scope, project.0, asks(3, 2, 0, true), None, "v-3")
        .await
        .unwrap();
    assert_eq!(changed.version, 2);
    let latest = store
        .get_verification_settings(scope, project.0)
        .await
        .unwrap();
    assert_eq!(latest.settings.agent_reviewers, 3);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lower_scope_only_tightens_what_it_inherits(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let repo = repository(&store, project, "main").await;
    store
        .set_verification_settings(
            GuardrailScope::Project,
            project.0,
            asks(3, 2, 0, true),
            None,
            "p",
        )
        .await
        .unwrap();
    // The repository asks for less everywhere but one more approval.
    store
        .set_verification_settings(
            GuardrailScope::Repository,
            repo.0,
            asks(3, 3, 0, false),
            None,
            "r",
        )
        .await
        .unwrap();

    let effective = store
        .effective_verification(GuardrailScope::Repository, repo.0)
        .await
        .unwrap();

    assert_eq!(effective.from.len(), 2);
    assert!(
        effective.settings.tests,
        "a repository cannot turn tests off"
    );
    assert_eq!(effective.settings.quorum, 3);
    assert_eq!(effective.settings.agent_reviewers, 3);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn settings_nobody_could_satisfy_are_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    for impossible in [
        // Three approvals from agents, one reviewer.
        asks(1, 3, 0, false),
        // More operator approvals than the quorum.
        asks(2, 1, 2, false),
        VerificationSettings {
            container_required: true,
            ..asks(0, 1, 1, false)
        },
    ] {
        let refused = store
            .set_verification_settings(
                GuardrailScope::Project,
                project.0,
                impossible,
                None,
                "impossible",
            )
            .await;
        assert!(refused.is_err(), "{impossible:?}");
    }
    let none = store
        .get_verification_settings(GuardrailScope::Project, project.0)
        .await
        .unwrap();
    assert_eq!(none.version, 0, "nothing was saved");
}
