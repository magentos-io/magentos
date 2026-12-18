//! Guardrail sets against a real PostgreSQL: versions, replay, scopes, log.

use crate::common;

use common::{project, repository, store};
use magentos_contracts::{GuardrailScope, GuardrailSet};
use sqlx::PgPool;

const WARN: &str = "
guardrails:
  - name: big-change
    moments: [propose]
    when: { type: change_size_over, files: 20 }
    then: { type: warn }
";

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn guardrails_are_versioned_replayed_inherited_and_logged(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let repo = repository(&store, project, "main").await;
    let set = GuardrailSet::parse(WARN).unwrap();

    let empty = store
        .get_guardrails(GuardrailScope::Project, project.0)
        .await
        .unwrap();
    assert_eq!(empty.version, 0);

    let first = store
        .set_guardrails(GuardrailScope::Project, project.0, set.clone(), None, "g-1")
        .await
        .unwrap();
    assert_eq!(first.version, 1);
    // The same key replays, and the same document adds no version.
    let replay = store
        .set_guardrails(GuardrailScope::Project, project.0, set.clone(), None, "g-1")
        .await
        .unwrap();
    assert_eq!(replay, first);
    let same = store
        .set_guardrails(GuardrailScope::Project, project.0, set.clone(), None, "g-2")
        .await
        .unwrap();
    assert_eq!(same.version, 1);
    let changed = GuardrailSet::parse(&WARN.replace("20", "30")).unwrap();
    let second = store
        .set_guardrails(GuardrailScope::Project, project.0, changed, None, "g-3")
        .await
        .unwrap();
    assert_eq!(second.version, 2);

    // A repository inherits its project's guardrails and adds its own.
    store
        .set_guardrails(GuardrailScope::Repository, repo.0, set, None, "g-4")
        .await
        .unwrap();
    let effective = store
        .effective_guardrails(GuardrailScope::Repository, repo.0)
        .await
        .unwrap();
    let scopes: Vec<_> = effective.iter().map(|s| (s.scope, s.version)).collect();
    assert_eq!(
        scopes,
        [
            (GuardrailScope::Project, 2),
            (GuardrailScope::Repository, 1)
        ]
    );

    // A scope that does not exist is refused, and every version is logged.
    assert!(
        store
            .set_guardrails(
                GuardrailScope::Project,
                uuid::Uuid::new_v4(),
                GuardrailSet::default(),
                None,
                "g-5"
            )
            .await
            .is_err()
    );
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM change_log WHERE table_name = 'guardrail_sets'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(logged, 3);
}
