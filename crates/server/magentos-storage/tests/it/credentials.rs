//! Integration tests for server-side connection credential access.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use magentos_contracts::{
    ConnectionAuthMethod, ConnectionId, ConnectionOwner, ConnectionProvider,
    CreateConnectionRequest, CreateOrganizationRequest, CreateProjectRequest, OrganizationId,
    ProjectId, ProjectOwner,
};
use magentos_storage::{SecretCipher, StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

const TOKEN: &str = "ghp_super_secret_token";

fn store(pool: PgPool) -> Store {
    let cipher = SecretCipher::from_base64(&STANDARD.encode([9_u8; 32]), "v1".to_owned())
        .expect("test key must be valid");
    Store::with_secret_cipher(pool, cipher)
}

async fn organization(store: &Store, name: &str) -> OrganizationId {
    store
        .create_organization(
            CreateOrganizationRequest {
                name: name.to_owned(),
            },
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap()
        .id
}

async fn project(store: &Store, owner: OrganizationId, key: &str) -> ProjectId {
    store
        .create_project(
            CreateProjectRequest {
                name: key.to_owned(),
                owner: ProjectOwner::Organization(owner),
            },
            key,
        )
        .await
        .unwrap()
        .id
}

async fn github_connection(store: &Store, owner: ConnectionOwner) -> ConnectionId {
    store
        .create_connection(
            CreateConnectionRequest {
                owner,
                provider: ConnectionProvider::new("github").unwrap(),
                auth_method: ConnectionAuthMethod::PersonalAccessToken,
                name: "github".to_owned(),
                provider_config: serde_json::json!({"base_url": "https://github.example.com"}),
                credential: Some(TOKEN.to_owned()),
            },
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap()
        .id
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_connection_credential_round_trips_through_encryption(pool: PgPool) {
    let store = store(pool.clone());
    let organization = organization(&store, "platform").await;
    let id = github_connection(&store, ConnectionOwner::Organization(organization)).await;

    let credential = store.connection_credential(id).await.unwrap();

    assert_eq!(credential.secret(), Some(TOKEN));
    assert_eq!(credential.provider.as_str(), "github");
    assert_eq!(
        credential.auth_method,
        ConnectionAuthMethod::PersonalAccessToken
    );
    assert_eq!(
        credential.provider_config["base_url"],
        "https://github.example.com"
    );

    let stored: Vec<u8> = sqlx::query_scalar("SELECT ciphertext FROM encrypted_secrets LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        !stored
            .windows(TOKEN.len())
            .any(|window| window == TOKEN.as_bytes()),
        "the credential must not be stored in plaintext"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn credential_debug_output_never_reveals_the_secret(pool: PgPool) {
    let store = store(pool);
    let organization = organization(&store, "platform").await;
    let id = github_connection(&store, ConnectionOwner::Organization(organization)).await;

    let credential = store.connection_credential(id).await.unwrap();

    let rendered = format!("{credential:?}");
    assert!(!rendered.contains(TOKEN), "{rendered}");
    assert!(rendered.contains("<redacted>"), "{rendered}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn public_connections_have_no_secret(pool: PgPool) {
    let store = store(pool.clone());
    let organization = organization(&store, "platform").await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO connections (id, organization_id, provider, auth_method, name, status)
         VALUES ($1, $2, 'generic_git', 'public', 'public-origin', 'active')",
    )
    .bind(id)
    .bind(organization.0)
    .execute(&pool)
    .await
    .unwrap();

    let credential = store.connection_credential(ConnectionId(id)).await.unwrap();

    assert_eq!(credential.secret(), None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn unknown_connections_are_not_found(pool: PgPool) {
    let store = store(pool);

    let error = store
        .connection_credential(ConnectionId(Uuid::new_v4()))
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::ConnectionNotFound));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn revoked_and_reconnect_required_connections_are_rejected(pool: PgPool) {
    let store = store(pool.clone());
    let organization = organization(&store, "platform").await;
    let id = github_connection(&store, ConnectionOwner::Organization(organization)).await;

    for status in ["revoked", "reconnect_required"] {
        sqlx::query("UPDATE connections SET status = $1 WHERE id = $2")
            .bind(status)
            .bind(id.0)
            .execute(&pool)
            .await
            .unwrap();

        let error = store.connection_credential(id).await.unwrap_err();

        assert!(
            matches!(error, StorageError::ConnectionNotActive),
            "{status}"
        );
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_store_without_a_cipher_cannot_decrypt(pool: PgPool) {
    let id = {
        let store = store(pool.clone());
        let organization = organization(&store, "platform").await;
        github_connection(&store, ConnectionOwner::Organization(organization)).await
    };

    let error = Store::new(pool)
        .connection_credential(id)
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::SecretCipherNotConfigured));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_project_may_only_use_connections_of_its_owner_or_itself(pool: PgPool) {
    let store = store(pool);
    let platform = organization(&store, "platform").await;
    let other = organization(&store, "other").await;
    let platform_project = project(&store, platform, "platform-project").await;
    let other_project = project(&store, other, "other-project").await;
    let org_connection = github_connection(&store, ConnectionOwner::Organization(platform)).await;

    let allowed = store
        .connection_credential_for_project(org_connection, platform_project)
        .await
        .unwrap();
    assert_eq!(allowed.secret(), Some(TOKEN));

    let denied = store
        .connection_credential_for_project(org_connection, other_project)
        .await
        .unwrap_err();
    assert!(matches!(denied, StorageError::ConnectionNotUsable));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn jira_and_other_registered_providers_can_be_stored(pool: PgPool) {
    let store = store(pool);
    let organization = organization(&store, "platform").await;

    let connection = store
        .create_connection(
            CreateConnectionRequest {
                owner: ConnectionOwner::Organization(organization),
                provider: ConnectionProvider::new("jira").unwrap(),
                auth_method: ConnectionAuthMethod::PersonalAccessToken,
                name: "jira".to_owned(),
                provider_config: serde_json::json!({
                    "base_url": "https://acme.atlassian.net",
                    "email": "dev@acme.test",
                }),
                credential: Some("jira-api-token".to_owned()),
            },
            &Uuid::new_v4().to_string(),
        )
        .await
        .expect("the database must accept the jira provider");

    let credential = store.connection_credential(connection.id).await.unwrap();
    assert_eq!(credential.provider.as_str(), "jira");
    assert_eq!(credential.secret(), Some("jira-api-token"));
}
