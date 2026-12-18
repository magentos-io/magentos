//! HTTP-level tests for environments and variables: managed by the operator,
//! delivered to the lease holder only as far as the environment's agent
//! access allows, and removed with their contents.

use std::sync::Arc;

use axum::{
    Router,
    http::{Method, StatusCode},
    middleware::map_request,
};
use magentos_providers::InMemorySecretStore;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{
    TEST_ROOT_KEY, agent_token, get_as, operator_by_default, post, post_as, project_body,
    seed_owner, send,
};
use crate::{routes::router, state::AppState};

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn app_with_vault(pool: PgPool) -> (Router, Arc<InMemorySecretStore>) {
    let vault = Arc::new(InMemorySecretStore::default());
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let state = AppState::new(pool, cipher).with_secrets(vault.clone());
    (router(state).layer(map_request(operator_by_default)), vault)
}

async fn put(app: &Router, path: &str, key: &str, body: Value) -> (StatusCode, Value) {
    send(app, Method::PUT, path, None, Some(key), Some(body)).await
}

/// `(project_id, task_id, agent token, lease epoch)` of a claimed task.
async fn claimed_task(app: &Router, environment: Option<&str>) -> (String, String, String, i64) {
    let (_, project) = post(app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (_, repository) = post(
        app,
        "/v1/repositories",
        Some("repository"),
        json!({
            "project_id": project_id,
            "name": "app",
            "git_remote_url": "https://example.com/app.git",
            "default_ref": null,
            "connection_id": null,
        }),
    )
    .await;
    let (_, task) = post(
        app,
        "/v1/tasks",
        Some("task"),
        json!({"repository_id": repository["id"], "title": "t", "base_sha": BASE_SHA, "environment": environment}),
    )
    .await;
    let task_id = task["id"].as_str().unwrap().to_owned();
    let (_, token) = agent_token(app, &project_id, "holder").await;
    let (_, lease) = post_as(
        app,
        &token,
        &format!("/v1/tasks/{task_id}/claim"),
        "claim",
        json!({}),
    )
    .await;
    let epoch = lease["lease_epoch"].as_i64().unwrap();
    (project_id, task_id, token, epoch)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_environment_starts_closed_to_agents_and_lists_its_variables(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool);
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let id = project["id"].as_str().unwrap();

    let (status, environment) = put(
        &app,
        &format!("/v1/projects/{id}/environments/test"),
        "env-1",
        json!({"description": "Integration"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{environment}");
    assert_eq!(environment["agent_variables"], "none");
    assert_eq!(environment["agent_secrets"], "none");
    assert_eq!(environment["revision"], 1);

    let (status, variable) = put(
        &app,
        &format!("/v1/projects/{id}/variables/RUST_LOG?environment=test"),
        "var-1",
        json!({"value": "debug"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{variable}");
    assert_eq!(variable["value"], "debug");
    assert_eq!(variable["environment"], "test");
    assert_eq!(variable["exposure"], "harness");

    let (_, list) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{id}/variables"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(list["variables"].as_array().unwrap().len(), 1);
    let (_, environments) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{id}/environments"),
        None,
        None,
        None,
    )
    .await;
    // Changing the variable raised the environment's revision.
    assert_eq!(environments["environments"][0]["revision"], 2);

    let (status, error) = put(
        &app,
        &format!("/v1/projects/{id}/environments/Bad_Name"),
        "env-2",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_lease_holder_gets_the_base_layer_and_an_open_environment_only(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool.clone());
    let (project_id, task_id, token, epoch) = claimed_task(&app, None).await;
    let variables = format!("/v1/projects/{project_id}/variables");
    for (key, path, value) in [
        ("v1", format!("{variables}/BASE_ONLY"), "base"),
        (
            "v2",
            format!("{variables}/RUST_LOG?environment=test"),
            "debug",
        ),
    ] {
        let (status, body) = put(&app, &path, key, json!({"value": value})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, _) = put(
        &app,
        &format!("/v1/projects/{project_id}/environments/test"),
        "env",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE repositories SET agent_environment = 'test'")
        .execute(&pool)
        .await
        .unwrap();

    let path = format!("/v1/tasks/{task_id}/environment?lease_epoch={epoch}");
    let names = |body: &Value| -> Vec<String> {
        body["variables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|variable| variable["name"].as_str().unwrap().to_owned())
            .collect()
    };

    // Closed: only the base layer reaches the agent.
    let (status, closed) = get_as(&app, &token, &path).await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert_eq!(names(&closed), ["BASE_ONLY"]);

    // Opened for reading: the environment's variables join.
    let (status, _) = put(
        &app,
        &format!("/v1/projects/{project_id}/environments/test"),
        "open",
        json!({"agent_variables": "read"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, open) = get_as(&app, &token, &path).await;
    assert_eq!(names(&open), ["BASE_ONLY", "RUST_LOG"]);
    assert_eq!(open["environment"], "test");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_an_environment_removes_its_variables_and_secret_values(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool);
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let id = project["id"].as_str().unwrap();
    put(
        &app,
        &format!("/v1/projects/{id}/environments/test"),
        "e",
        json!({}),
    )
    .await;
    put(
        &app,
        &format!("/v1/projects/{id}/variables/A_VAR?environment=test"),
        "v",
        json!({"value": "1"}),
    )
    .await;
    let (status, secret) = put(
        &app,
        &format!("/v1/projects/{id}/secrets/A_SECRET?environment=test"),
        "s",
        json!({"value": "hidden"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{secret}");

    let stored = format!("projects/{id}/env/test/A_SECRET");
    assert_eq!(vault.value(&stored).as_deref(), Some("hidden"));
    let path = format!("/v1/projects/{id}/environments/test");
    let (status, deleted) = send(&app, Method::DELETE, &path, None, Some("d1"), None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(vault.value(&stored), None, "the value left the vault");
    let (_, list) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{id}/variables"),
        None,
        None,
        None,
    )
    .await;
    assert!(list["variables"].as_array().unwrap().is_empty());
    let (status, _) = send(&app, Method::DELETE, &path, None, Some("d2"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_naming_its_environment_gets_it_without_a_repository_default(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app, Some("test")).await;
    for (path, body) in [
        (
            format!("/v1/projects/{project_id}/environments/test"),
            json!({"agent_variables": "read"}),
        ),
        (
            format!("/v1/projects/{project_id}/variables/RUST_LOG?environment=test"),
            json!({"value": "debug"}),
        ),
    ] {
        let (status, answer) = put(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    let (status, delivered) = get_as(
        &app,
        &token,
        &format!("/v1/tasks/{task_id}/environment?lease_epoch={epoch}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["environment"], "test");
    assert_eq!(delivered["variables"][0]["name"], "RUST_LOG");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_proposes_and_a_person_decides(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app, Some("test")).await;
    let propose = |key: &'static str, body: Value| {
        let (app, token, task_id) = (app.clone(), token.clone(), task_id.clone());
        async move {
            post_as(
                &app,
                &token,
                &format!("/v1/tasks/{task_id}/environment/changes"),
                key,
                body,
            )
            .await
        }
    };
    let set = json!({
        "lease_epoch": epoch, "kind": "set_variable", "name": "RUST_LOG",
        "value": "trace", "note": "the failing test needs it",
    });

    // The environment is closed to agents: they may not propose.
    put(
        &app,
        &format!("/v1/projects/{project_id}/environments/test"),
        "env",
        json!({}),
    )
    .await;
    let (status, refused) = propose("p0", set.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");

    // Opened for read and write, it takes the proposal and applies nothing yet.
    put(
        &app,
        &format!("/v1/projects/{project_id}/environments/test"),
        "open",
        json!({"agent_variables": "read_write", "agent_secrets": "write"}),
    )
    .await;
    let (status, change) = propose("p1", set).await;
    assert_eq!(status, StatusCode::CREATED, "{change}");
    assert_eq!(change["status"], "pending");
    let variables = format!("/v1/projects/{project_id}/variables");
    let (_, list) = send(&app, Method::GET, &variables, None, None, None).await;
    assert!(list["variables"].as_array().unwrap().is_empty());

    // A secret is requested by name; a value is refused.
    let (status, _) = propose(
        "p2",
        json!({"lease_epoch": epoch, "kind": "request_secret", "name": "API_KEY", "value": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The person sees it pending, approves it, and it is applied once.
    let changes = format!("/v1/projects/{project_id}/environment-changes?pending=true");
    let (_, waiting) = send(&app, Method::GET, &changes, None, None, None).await;
    assert_eq!(waiting["changes"].as_array().unwrap().len(), 1);
    let id = change["id"].as_str().unwrap();
    let approve = format!("/v1/environment-changes/{id}/approve");
    let (status, approved) = post(&app, &approve, Some("a1"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    let (_, list) = send(&app, Method::GET, &variables, None, None, None).await;
    assert_eq!(list["variables"][0]["value"], "trace");
    let (status, _) = post(&app, &approve, Some("a2"), json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "a decided change is final");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_parcel_seals_secrets_to_the_runners_key(pool: PgPool) {
    use magentos_contracts::decode_hex;
    use magentos_crypto::{Context, Envelope, RecipientKey, SealedBox, open_sealed};

    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app, Some("test")).await;
    for (path, body) in [
        (
            format!("/v1/projects/{project_id}/environments/test"),
            json!({"agent_variables": "read", "agent_secrets": "read", "require_trusted_host": false}),
        ),
        (
            format!("/v1/projects/{project_id}/variables/RUST_LOG?environment=test"),
            json!({"value": "debug"}),
        ),
        (
            format!("/v1/projects/{project_id}/secrets/API_KEY?environment=test"),
            json!({"value": "s3cret-value"}),
        ),
    ] {
        let (status, answer) = put(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    // Without a key the secrets travel plain, and every part says it arrived.
    let base = format!("/v1/tasks/{task_id}/parcel?lease_epoch={epoch}");
    let (status, plain) = get_as(&app, &token, &base).await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    assert_eq!(plain["secrets"]["mode"], "plain");
    assert_eq!(plain["secrets"]["secrets"][0]["value"], "s3cret-value");
    assert_eq!(plain["variables"][0]["name"], "RUST_LOG");
    assert_eq!(plain["parts"].as_array().unwrap().len(), 3);

    // With one, the answer holds no value in the clear and only that key opens it.
    let key = RecipientKey::generate();
    let hex: String = key.public().iter().map(|b| format!("{b:02x}")).collect();
    let (status, sealed) = get_as(&app, &token, &format!("{base}&recipient={hex}")).await;
    assert_eq!(status, StatusCode::OK, "{sealed}");
    assert!(!sealed.to_string().contains("s3cret-value"));
    assert_eq!(sealed["secrets"]["mode"], "sealed");
    let received = SealedBox {
        ephemeral_public: decode_hex(sealed["secrets"]["ephemeral_public"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap(),
        envelope: Envelope::from_bytes(
            decode_hex(sealed["secrets"]["envelope"].as_str().unwrap()).unwrap(),
        ),
    };
    let context = Context::new("parcel.secrets")
        .with(&task_id)
        .with(epoch.to_string());
    let opened = open_sealed(&key, &context, &received).unwrap();
    assert!(String::from_utf8_lossy(&opened).contains("s3cret-value"));
    assert!(open_sealed(&RecipientKey::generate(), &context, &received).is_err());

    // A malformed key is refused before anything is read.
    let (status, _) = get_as(&app, &token, &format!("{base}&recipient=nothex")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn secrets_go_only_to_a_key_a_trusted_host_certified(pool: PgPool) {
    use magentos_contracts::{TaskId, recipient_message};
    use magentos_crypto::{HostKey, RecipientKey};

    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app, Some("test")).await;
    for (path, body) in [
        (
            format!("/v1/projects/{project_id}/environments/test"),
            json!({"agent_variables": "read", "agent_secrets": "read"}),
        ),
        (
            format!("/v1/projects/{project_id}/secrets/API_KEY?environment=test"),
            json!({"value": "s3cret-value"}),
        ),
    ] {
        let (status, answer) = put(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    assert!(
        vault
            .value(&format!("projects/{project_id}/env/test/API_KEY"))
            .is_some()
    );

    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let host = HostKey::generate();
    let attempt = RecipientKey::generate();
    let recipient = hex(&attempt.public());
    let task = TaskId(task_id.parse().unwrap());
    let signed = |key: &HostKey| hex(&key.sign(&recipient_message(task, epoch, &recipient)));
    let parcel = |signature: Option<String>| {
        let (app, token) = (app.clone(), token.clone());
        let (task_id, recipient) = (task_id.clone(), recipient.clone());
        async move {
            let signature = signature
                .map(|s| format!("&signature={s}"))
                .unwrap_or_default();
            get_as(
                &app,
                &token,
                &format!(
                    "/v1/tasks/{task_id}/parcel?lease_epoch={epoch}&recipient={recipient}{signature}"
                ),
            )
            .await
        }
    };
    let secrets_part = |parcel: &Value| {
        parcel["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["name"] == "secrets")
            .unwrap()
            .clone()
    };

    // No signature: withheld, and no value in the answer.
    let (status, answer) = parcel(None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(secrets_part(&answer)["status"], "withheld");
    assert!(!answer.to_string().contains("s3cret-value"));

    // Signed, but the host registered no key.
    let (_, answer) = parcel(Some(signed(&host))).await;
    assert_eq!(secrets_part(&answer)["status"], "withheld");

    // The host registers its key; still not trusted.
    let host_id = uuid::Uuid::new_v4();
    let (status, registered) = send(
        &app,
        Method::PUT,
        &format!("/v1/runner-hosts/{host_id}"),
        Some(&token),
        Some("register"),
        Some(json!({"name": "box", "public_key": hex(&host.public())})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    let (_, answer) = parcel(Some(signed(&host))).await;
    assert_eq!(secrets_part(&answer)["status"], "withheld");

    // Another key cannot replace the registered one.
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/v1/runner-hosts/{host_id}"),
        Some(&token),
        Some("swap"),
        Some(json!({"name": "box", "public_key": hex(&HostKey::generate().public())})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // An operator trusts the host. A signature by another key still fails;
    // the host's own opens the way.
    let (status, trusted) = put(
        &app,
        &format!("/v1/runner-hosts/{host_id}/trust"),
        "trust",
        json!({"trusted": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{trusted}");
    let (_, answer) = parcel(Some(signed(&HostKey::generate()))).await;
    assert_eq!(secrets_part(&answer)["status"], "withheld");
    let (_, answer) = parcel(Some(signed(&host))).await;
    assert_eq!(secrets_part(&answer)["status"], "ok");
    assert_eq!(answer["secrets"]["mode"], "sealed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_older_routes_do_not_bypass_the_trusted_host_rule(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app, Some("test")).await;
    for (path, body) in [
        (
            format!("/v1/projects/{project_id}/environments/test"),
            json!({"agent_variables": "read", "agent_secrets": "read"}),
        ),
        (
            format!("/v1/projects/{project_id}/secrets/API_KEY?environment=test"),
            json!({"value": "s3cret-value"}),
        ),
    ] {
        let (status, answer) = put(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    for route in ["environment", "secrets"] {
        let (status, answer) = get_as(
            &app,
            &token,
            &format!("/v1/tasks/{task_id}/{route}?lease_epoch={epoch}"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}: {answer}");
        assert!(!answer.to_string().contains("s3cret-value"));
    }

    // An environment that does not ask for a trusted host serves them as before.
    let (status, _) = put(
        &app,
        &format!("/v1/projects/{project_id}/environments/test"),
        "relax",
        json!({"require_trusted_host": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = get_as(
        &app,
        &token,
        &format!("/v1/tasks/{task_id}/environment?lease_epoch={epoch}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["secrets"][0]["value"], "s3cret-value");
}

/// The app with secrets in memory and a fake platform behind `github`.
fn app_with_platform(
    pool: PgPool,
    platform: magentos_providers::InMemoryEnvironmentTarget,
) -> (Router, Arc<InMemorySecretStore>) {
    let vault = Arc::new(InMemorySecretStore::default());
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let state = AppState::new(pool, cipher)
        .with_secrets(vault.clone())
        .with_environment_target(platform);
    (router(state).layer(map_request(operator_by_default)), vault)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_mirrors_variables_and_secrets_and_a_pull_brings_variables_in(pool: PgPool) {
    use magentos_providers::InMemoryEnvironmentTarget;

    seed_owner(&pool).await;
    let platform = InMemoryEnvironmentTarget::default()
        .with_variable("STALE", "old")
        .with_variable("REMOTE_ONLY", "theirs")
        .with_secret("REMOTE_SECRET", "hidden");
    let (app, _vault) = app_with_platform(pool, platform.clone());
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let id = project["id"].as_str().unwrap();
    let (status, connection) = post(
        &app,
        "/v1/connections",
        Some("connection"),
        json!({
            "name": "gh",
            "owner": {"owner_type": "organization", "owner_id": uuid::Uuid::nil()},
            "provider": "github",
            "auth_method": "personal_access_token",
            "provider_config": {},
            "credential": "ghp_token",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");

    for (path, body) in [
        (
            format!("/v1/projects/{id}/variables/STALE?environment=test"),
            json!({"value": "new"}),
        ),
        (
            format!("/v1/projects/{id}/variables/FRESH?environment=test"),
            json!({"value": "fresh"}),
        ),
        (
            format!("/v1/projects/{id}/secrets/API_KEY?environment=test"),
            json!({"value": "s3cret-value"}),
        ),
    ] {
        let (status, answer) = put(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    // A push link from `test`: planned first, nothing changes until it runs.
    let links = format!("/v1/projects/{id}/sync-links");
    let (status, link) = post(
        &app,
        &links,
        Some("link"),
        json!({
            "environment": "test",
            "connection_id": connection["id"],
            "repository": "acme/app",
            "direction": "push",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{link}");
    let link_id = link["id"].as_str().unwrap();
    let (status, plan) = post(&app, &format!("{links}/{link_id}/plan"), None, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["variables"].as_array().unwrap().len(), 2);
    assert!(
        plan["secrets"][0]["value"].is_null(),
        "a plan never shows a secret"
    );
    assert_eq!(platform.variable("FRESH"), None, "planning changed nothing");

    let (status, run) = post(
        &app,
        &format!("{links}/{link_id}/run"),
        Some("run"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert_eq!(run["failures"], json!([]));
    assert_eq!(platform.variable("FRESH").as_deref(), Some("fresh"));
    assert_eq!(platform.variable("STALE").as_deref(), Some("new"));
    assert_eq!(platform.secret("API_KEY").as_deref(), Some("s3cret-value"));
    assert_eq!(
        platform.variable("REMOTE_ONLY").as_deref(),
        Some("theirs"),
        "nothing is deleted unless the link prunes"
    );
    let (_, listed) = send(&app, Method::GET, &links, None, None, None).await;
    assert_eq!(listed["links"][0]["last_status"], "ok");

    // A pull link into `staging` brings the platform's variables in and
    // only names the secret it cannot read.
    let (_, pull) = post(
        &app,
        &links,
        Some("pull"),
        json!({
            "environment": "staging",
            "connection_id": connection["id"],
            "repository": "acme/app",
            "direction": "pull",
        }),
    )
    .await;
    let pull_id = pull["id"].as_str().unwrap();
    let (_, plan) = post(&app, &format!("{links}/{pull_id}/plan"), None, json!({})).await;
    assert!(
        plan["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step["name"] == "REMOTE_SECRET" && step["action"] == "missing")
    );
    let (status, run) = post(
        &app,
        &format!("{links}/{pull_id}/run"),
        Some("pull-run"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let (_, variables) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{id}/variables"),
        None,
        None,
        None,
    )
    .await;
    assert!(
        variables["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|variable| {
                variable["name"] == "REMOTE_ONLY"
                    && variable["environment"] == "staging"
                    && variable["value"] == "theirs"
            }),
        "{variables}"
    );

    // A link to a connection the project cannot use is refused.
    let (status, _) = post(
        &app,
        &links,
        Some("foreign"),
        json!({
            "connection_id": uuid::Uuid::new_v4(),
            "repository": "acme/app",
            "direction": "push",
        }),
    )
    .await;
    assert_ne!(status, StatusCode::CREATED);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_run_goes_on_past_a_step_the_platform_refuses_and_says_which(pool: PgPool) {
    use magentos_providers::InMemoryEnvironmentTarget;

    seed_owner(&pool).await;
    let platform = InMemoryEnvironmentTarget::default().refusing("BAD");
    let (app, _vault) = app_with_platform(pool, platform.clone());
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let id = project["id"].as_str().unwrap();
    let (_, connection) = post(
        &app,
        "/v1/connections",
        Some("connection"),
        json!({
            "name": "gh",
            "owner": {"owner_type": "organization", "owner_id": uuid::Uuid::nil()},
            "provider": "github",
            "auth_method": "personal_access_token",
            "provider_config": {},
            "credential": "ghp_token",
        }),
    )
    .await;
    for name in ["BAD", "GOOD"] {
        let path = format!("/v1/projects/{id}/variables/{name}");
        put(&app, &path, &path, json!({"value": "x"})).await;
    }
    let links = format!("/v1/projects/{id}/sync-links");
    let (_, link) = post(
        &app,
        &links,
        Some("link"),
        json!({"connection_id": connection["id"], "repository": "acme/app", "direction": "push"}),
    )
    .await;
    let link_id = link["id"].as_str().unwrap();
    let (status, run) = post(
        &app,
        &format!("{links}/{link_id}/run"),
        Some("run"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert_eq!(run["applied"], 1);
    assert!(run["failures"][0].as_str().unwrap().contains("BAD"));
    assert_eq!(platform.variable("GOOD").as_deref(), Some("x"));
    let (_, listed) = send(&app, Method::GET, &links, None, None, None).await;
    assert_eq!(listed["links"][0]["last_status"], "failed");
}
