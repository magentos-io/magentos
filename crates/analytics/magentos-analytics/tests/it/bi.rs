//! BI access: a role reads the `bi` views for the projects it was granted,
//! however it sets the settings the service's reader trusts.
//!
//! Requires `DATABASE_URL` with a superuser, as Compose's is: the test
//! creates roles of its own, logs in as them with `SET SESSION
//! AUTHORIZATION`, and drops them after.

use crate::common;

use common::two_projects;
use magentos_analytics::bi::{self, BiError};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// How many rows of `view` the login `role` reads, or `None` when it may
/// not read it at all.
async fn read_as(connection: &mut PgConnection, role: &str, view: &str) -> Option<i64> {
    sqlx::query(&format!("SET SESSION AUTHORIZATION {role}"))
        .execute(&mut *connection)
        .await
        .unwrap();
    // What the service's reader is trusted to say: here it must not count.
    sqlx::query("SELECT set_config('magentos.scope', 'deployment', false)")
        .execute(&mut *connection)
        .await
        .unwrap();
    let count = sqlx::query_scalar(&format!("SELECT count(*) FROM {view}"))
        .fetch_one(&mut *connection)
        .await
        .ok();
    sqlx::query("RESET SESSION AUTHORIZATION")
        .execute(&mut *connection)
        .await
        .unwrap();
    count
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_role_reads_only_the_projects_it_was_granted(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    let suffix = Uuid::new_v4().simple().to_string();
    let (analyst, auditor) = (
        format!("bi_analyst_{suffix}"),
        format!("bi_auditor_{suffix}"),
    );
    for role in [&analyst, &auditor] {
        sqlx::query(&format!("CREATE ROLE {role} NOLOGIN"))
            .execute(&pool)
            .await
            .unwrap();
    }
    let mut connection = pool.acquire().await.unwrap();

    assert_eq!(
        read_as(&mut connection, &analyst, "bi.attempts").await,
        None,
        "no grant, no access"
    );

    bi::grant(&pool, &analyst, Some(first.project), None)
        .await
        .unwrap();
    bi::grant(&pool, &analyst, Some(first.project), None)
        .await
        .unwrap();
    assert_eq!(
        read_as(&mut connection, &analyst, "bi.attempts").await,
        Some(2)
    );
    assert_eq!(
        read_as(&mut connection, &analyst, "bi.projects").await,
        Some(1)
    );
    assert_eq!(
        read_as(&mut connection, &analyst, "bi.usage").await,
        Some(1)
    );

    bi::grant(&pool, &auditor, None, None).await.unwrap();
    assert_eq!(
        read_as(&mut connection, &auditor, "bi.attempts").await,
        Some(4),
        "every project"
    );
    assert_eq!(bi::list(&pool).await.unwrap().len(), 2);

    assert_eq!(bi::revoke(&pool, &analyst, None, None).await.unwrap(), 1);
    assert_eq!(
        read_as(&mut connection, &analyst, "bi.attempts").await,
        None,
        "membership taken back"
    );

    let superuser: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(matches!(
        bi::grant(&pool, &superuser, None, None).await,
        Err(BiError::Unlimited(_))
    ));
    assert!(matches!(
        bi::grant(&pool, "no_such_role_anywhere", None, None).await,
        Err(BiError::UnknownRole(_))
    ));

    drop(connection);
    bi::revoke(&pool, &auditor, None, None).await.unwrap();
    for role in [&analyst, &auditor] {
        sqlx::query(&format!("DROP ROLE {role}"))
            .execute(&pool)
            .await
            .unwrap();
    }
}
