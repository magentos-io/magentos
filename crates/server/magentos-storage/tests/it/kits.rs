//! Kit settings and images against a real PostgreSQL: versions, narrowing,
//! who may set them, and a build that is accepted only when it matches.

use crate::common;

use common::{agent, project, store};
use magentos_contracts::{
    ExecMode, GrantRequest, GrantSubject, ImageStatus, KitPolicy, KitSettings, Limits, Params,
    Principal, ReportImageBuild, RequestImageBuild, ScopeRef, UserId, UserPrincipal,
    access_capability,
};
use magentos_domain::catalog::Catalog;
use magentos_storage::StorageError;
use sqlx::PgPool;
use uuid::Uuid;

const CPP: &str = "io.magentos.lang.cpp";

fn settings(mode: ExecMode) -> KitSettings {
    KitSettings {
        enabled: Some(true),
        kits: [(
            CPP.to_owned(),
            KitPolicy {
                enabled: true,
                presets: None,
            },
        )]
        .into(),
        exec_mode: Some(mode),
        ..KitSettings::default()
    }
}

fn member() -> Principal {
    Principal::User(UserPrincipal {
        user_id: UserId(Uuid::new_v4()),
        admin: false,
    })
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn settings_are_versioned_replayed_and_only_narrow(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let catalog = Catalog::built_in();
    let organization = ScopeRef::organization(Uuid::nil());
    let below = ScopeRef::project(project.0);

    let empty = store.get_kit_settings(organization).await.unwrap();
    assert_eq!(empty.version, 0);

    let first = store
        .set_kit_settings(
            &Principal::Operator,
            organization,
            settings(ExecMode::Allowlist),
            &catalog,
            "s-1",
        )
        .await
        .unwrap();
    assert_eq!(first.version, 1);
    assert_eq!(
        store
            .set_kit_settings(
                &Principal::Operator,
                organization,
                settings(ExecMode::Allowlist),
                &catalog,
                "s-1"
            )
            .await
            .unwrap(),
        first
    );
    let same = store
        .set_kit_settings(
            &Principal::Operator,
            organization,
            settings(ExecMode::Allowlist),
            &catalog,
            "s-2",
        )
        .await
        .unwrap();
    assert_eq!(same.version, 1, "the same settings add no version");

    let narrower = KitSettings {
        exec_mode: Some(ExecMode::Preset),
        limits: Limits {
            memory_mib: Some(512),
            ..Limits::default()
        },
        ..KitSettings::default()
    };
    assert_eq!(
        store
            .set_kit_settings(&Principal::Operator, below, narrower, &catalog, "s-3")
            .await
            .unwrap()
            .version,
        1
    );
    let wider = KitSettings {
        exec_mode: Some(ExecMode::Any),
        ..KitSettings::default()
    };
    assert!(
        matches!(
            store
                .set_kit_settings(&Principal::Operator, below, wider, &catalog, "s-4")
                .await,
            Err(StorageError::InvalidRequest(_))
        ),
        "a project cannot widen what the organization allows"
    );

    let chain = store.kit_settings_chain(below).await.unwrap();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0].scope, organization, "widest first");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_someone_who_may_manage_kits_sets_them_and_a_pack_must_exist(pool: PgPool) {
    let store = store(&pool).await;
    let catalog = Catalog::built_in();
    let organization = ScopeRef::organization(Uuid::nil());

    assert!(matches!(
        store
            .set_kit_settings(
                &member(),
                organization,
                settings(ExecMode::Preset),
                &catalog,
                "m"
            )
            .await,
        Err(StorageError::AccessForbidden(_))
    ));
    let unknown = KitSettings {
        kits: [(
            "io.magentos.lang.nonesuch".to_owned(),
            KitPolicy {
                enabled: true,
                presets: None,
            },
        )]
        .into(),
        ..KitSettings::default()
    };
    assert!(matches!(
        store
            .set_kit_settings(&Principal::Operator, organization, unknown, &catalog, "u")
            .await,
        Err(StorageError::InvalidRequest(_))
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_image_is_accepted_only_when_the_build_matches_what_was_rendered(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let builder = agent(&store, project, "builder").await;
    let other = agent(&store, project, "other").await;
    let catalog = Catalog::built_in();
    let scope = ScopeRef::project(project.0);
    store
        .set_kit_settings(
            &Principal::Operator,
            ScopeRef::DEPLOYMENT,
            settings(ExecMode::Preset),
            &catalog,
            "s",
        )
        .await
        .unwrap();

    let requested = store
        .request_image_build(
            &Principal::Operator,
            RequestImageBuild {
                scope,
                pack: CPP.to_owned(),
            },
            &catalog,
            "i-1",
        )
        .await
        .unwrap();
    assert_eq!(requested.status, ImageStatus::Requested);
    assert!(requested.dockerfile.contains("FROM docker.io/library/gcc"));
    assert_eq!(requested.dockerfile_sha256.len(), 64);

    assert!(
        store
            .claim_image_build(&Principal::Agent(builder), "c-0")
            .await
            .unwrap()
            .is_none(),
        "an agent without io.magentos.kit.image.build builds nothing"
    );
    store
        .grant_access(
            &Principal::Operator,
            GrantRequest {
                subject: GrantSubject::Agent(builder.agent_id),
                capability: access_capability::KIT_IMAGE_BUILD.to_owned(),
                params: Params::none(),
                scope,
                ttl_seconds: Some(3600),
            },
            "g",
        )
        .await
        .unwrap();
    let claimed = store
        .claim_image_build(&Principal::Agent(builder), "c-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, requested.id);
    assert_eq!(claimed.status, ImageStatus::Building);
    assert!(
        store
            .claim_image_build(&Principal::Agent(builder), "c-2")
            .await
            .unwrap()
            .is_none(),
        "nothing else waits"
    );

    let digest = format!("sha256:{}", "d".repeat(64));
    let built = |sha: &str| ReportImageBuild {
        ok: true,
        dockerfile_sha256: sha.to_owned(),
        image_ref: Some("registry.example/kit:1".to_owned()),
        digest: Some(digest.clone()),
        log: String::new(),
    };
    assert!(
        matches!(
            store
                .report_image_build(
                    &Principal::Agent(other),
                    requested.id,
                    built(&requested.dockerfile_sha256),
                    "r-0"
                )
                .await,
            Err(StorageError::AccessForbidden(_))
        ),
        "only the agent that builds reports"
    );

    let rejected = store
        .report_image_build(
            &Principal::Agent(builder),
            requested.id,
            built(&"0".repeat(64)),
            "r-1",
        )
        .await
        .unwrap();
    assert_eq!(
        rejected.status,
        ImageStatus::Rejected,
        "a different Dockerfile is not accepted"
    );
    assert!(rejected.image_ref.is_none());
    assert!(
        store
            .verified_image(&store.scope_chain(scope).await.unwrap(), CPP)
            .await
            .unwrap()
            .is_none()
    );

    let second = store
        .request_image_build(
            &Principal::Operator,
            RequestImageBuild {
                scope,
                pack: CPP.to_owned(),
            },
            &catalog,
            "i-2",
        )
        .await
        .unwrap();
    store
        .claim_image_build(&Principal::Agent(builder), "c-3")
        .await
        .unwrap()
        .unwrap();
    let verified = store
        .report_image_build(
            &Principal::Agent(builder),
            second.id,
            built(&second.dockerfile_sha256),
            "r-2",
        )
        .await
        .unwrap();
    assert_eq!(verified.status, ImageStatus::Verified);
    assert_eq!(verified.digest.as_deref(), Some(digest.as_str()));
    let (reference, _) = store
        .verified_image(&store.scope_chain(scope).await.unwrap(), CPP)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reference, "registry.example/kit:1");
    assert!(
        matches!(
            store
                .report_image_build(
                    &Principal::Agent(builder),
                    second.id,
                    built(&second.dockerfile_sha256),
                    "r-3"
                )
                .await,
            Err(StorageError::AccessConflict(_))
        ),
        "a settled build is final"
    );
    assert_eq!(store.list_kit_images(scope).await.unwrap().len(), 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_image_needs_kits_to_be_on_and_the_capability(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "app").await;
    let catalog = Catalog::built_in();
    let scope = ScopeRef::project(project.0);
    let ask = RequestImageBuild {
        scope,
        pack: CPP.to_owned(),
    };

    assert!(
        matches!(
            store
                .request_image_build(&Principal::Operator, ask.clone(), &catalog, "i-0")
                .await,
            Err(StorageError::InvalidRequest(_))
        ),
        "kits are off"
    );
    store
        .set_kit_settings(
            &Principal::Operator,
            ScopeRef::DEPLOYMENT,
            settings(ExecMode::Preset),
            &catalog,
            "s",
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .request_image_build(&member(), ask, &catalog, "i-1")
            .await,
        Err(StorageError::AccessForbidden(_))
    ));
}
