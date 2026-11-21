//! HTTP-level tests for the OAuth flows: which client's app starts and
//! finishes a browser authorization, and the device flow.
//!
//! The provider is a mock server, so these tests prove what Magentos sends and
//! how it reads the answers, not how GitHub behaves.

use axum::{Router, http::StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path},
};

use super::{agent_token, get, post, post_as, project_body, seed_owner, tracker_app};

const CLI_REDIRECT: &str = "http://127.0.0.1:50209/callback";
const WEB_REDIRECT: &str = "https://console.example.test/oauth/callback";

/// An API whose database holds the OAuth apps of the command line (`github`)
/// and the web console (`github_web`), both pointed at a mock provider.
struct Provider {
    pool: PgPool,
    app: Router,
    server: MockServer,
}

impl Provider {
    async fn new(pool: PgPool) -> Self {
        seed_owner(&pool).await;
        let app = tracker_app(pool.clone());
        let server = MockServer::start().await;
        let provider = Self { pool, app, server };
        provider
            .register_app("github", "cli-client", "cli-secret", CLI_REDIRECT)
            .await;
        provider
            .register_app("github_web", "web-client", "web-secret", WEB_REDIRECT)
            .await;
        provider
    }

    /// Stores an OAuth app. Its secret is the credential of a throwaway
    /// connection, which is how the test reaches an encrypted secret through
    /// the public API.
    async fn register_app(&self, key: &str, client_id: &str, secret: &str, redirect: &str) {
        let (status, connection) = post(
            &self.app,
            "/v1/connections",
            Some(&Uuid::new_v4().to_string()),
            json!({
                "name": format!("secret-of-{key}"),
                "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
                "provider": "github",
                "auth_method": "personal_access_token",
                "provider_config": {},
                "credential": secret,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{connection}");
        sqlx::query(
            "INSERT INTO oauth_provider_configurations
                (provider, client_id, client_secret_id, authorization_url, token_url, scopes,
                 redirect_uri)
             SELECT $1, $2, secret_id, $3, $4, '[\"repo\"]'::jsonb, $5
             FROM connections WHERE id = $6",
        )
        .bind(key)
        .bind(client_id)
        .bind(format!("{}/login/oauth/authorize", self.server.uri()))
        .bind(format!("{}/login/oauth/access_token", self.server.uri()))
        .bind(redirect)
        .bind(Uuid::parse_str(connection["id"].as_str().unwrap()).unwrap())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    fn owner() -> Value {
        json!({"owner_type": "organization", "owner_id": Uuid::nil()})
    }

    async fn authorize(&self, client: Option<&str>) -> Url {
        let mut body = json!({
            "owner": Self::owner(), "provider": "github", "name": "work", "provider_config": {},
        });
        if let Some(client) = client {
            body["client"] = json!(client);
        }
        let (status, response) =
            post(&self.app, "/v1/connections/oauth/authorize", None, body).await;
        assert_eq!(status, StatusCode::CREATED, "{response}");
        Url::parse(response["authorization_url"].as_str().unwrap()).unwrap()
    }

    async fn start_device(&self) -> (StatusCode, Value) {
        post(
            &self.app,
            "/v1/connections/oauth/device",
            None,
            json!({"owner": Self::owner(), "provider": "github", "name": "terminal"}),
        )
        .await
    }

    async fn poll(&self, id: &str) -> (StatusCode, Value) {
        post(
            &self.app,
            "/v1/connections/oauth/device/poll",
            None,
            json!({"id": id}),
        )
        .await
    }

    /// Lets the next poll through, as if the interval had passed.
    async fn interval_passes(&self) {
        sqlx::query(
            "UPDATE oauth_device_authorizations SET next_poll_at = now() - interval '1 second'",
        )
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn device_code_is_issued(&self) {
        Mock::given(method("POST"))
            .and(path("/login/device/code"))
            .and(header("accept", "application/json"))
            .and(body_string_contains("client_id=cli-client"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "device_code": "dc-secret-value",
                "user_code": "WDJB-MJHT",
                "verification_uri": "https://github.com/login/device",
                "expires_in": 900,
                "interval": 5,
            })))
            .expect(1)
            .mount(&self.server)
            .await;
    }
}

fn query(url: &Url, name: &str) -> String {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| panic!("{name} missing from {url}"))
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn each_client_authorizes_with_its_own_app_and_redirect(pool: PgPool) {
    let provider = Provider::new(pool).await;

    let cli = provider.authorize(None).await;
    assert_eq!(query(&cli, "client_id"), "cli-client");
    assert_eq!(query(&cli, "redirect_uri"), CLI_REDIRECT);

    let web = provider.authorize(Some("web")).await;
    assert_eq!(query(&web, "client_id"), "web-client");
    assert_eq!(query(&web, "redirect_uri"), WEB_REDIRECT);
    assert_eq!(query(&web, "code_challenge_method"), "S256");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_web_authorization_is_exchanged_with_the_web_apps_redirect_and_secret(pool: PgPool) {
    let provider = Provider::new(pool).await;
    let state = query(&provider.authorize(Some("web")).await, "state");
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .and(header("accept", "application/json"))
        .and(body_string_contains("client_id=web-client"))
        .and(body_string_contains("client_secret=web-secret"))
        .and(body_string_contains(
            "redirect_uri=https%3A%2F%2Fconsole.example.test%2Foauth%2Fcallback",
        ))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "gho_granted", "token_type": "bearer", "scope": "repo",
        })))
        .expect(1)
        .mount(&provider.server)
        .await;

    let (status, connection) = post(
        &provider.app,
        "/v1/connections/oauth/complete",
        None,
        json!({"state": state, "code": "the-code"}),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED, "{connection}");
    assert_eq!(connection["auth_method"], "o_auth");
    assert_eq!(connection["provider"], "github");
    assert!(
        !connection.to_string().contains("gho_granted"),
        "the token never reaches the caller: {connection}"
    );

    // The authorization is single use.
    let (status, _) = post(
        &provider.app,
        "/v1/connections/oauth/complete",
        None,
        json!({"state": state, "code": "the-code"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_code_the_provider_refuses_is_a_validation_error_not_a_crash(pool: PgPool) {
    let provider = Provider::new(pool).await;
    let state = query(&provider.authorize(None).await, "state");
    // GitHub answers a bad code with 200 and an `error` field.
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "error": "bad_verification_code",
            "error_description": "The code passed is incorrect or expired.",
        })))
        .mount(&provider.server)
        .await;

    let (status, error) = post(
        &provider.app,
        "/v1/connections/oauth/complete",
        None,
        json!({"state": state, "code": "wrong"}),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "VALIDATION_FAILED");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("bad_verification_code")
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_web_client_needs_an_app_of_its_own(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);

    let (status, error) = post(
        &app,
        "/v1/connections/oauth/authorize",
        None,
        json!({
            "owner": Provider::owner(), "provider": "github", "name": "work",
            "provider_config": {}, "client": "web",
        }),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error["message"].as_str().unwrap().contains("web"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_device_authorization_keeps_the_device_code_on_the_server(pool: PgPool) {
    let provider = Provider::new(pool.clone()).await;
    provider.device_code_is_issued().await;

    let (status, started) = provider.start_device().await;

    assert_eq!(status, StatusCode::CREATED, "{started}");
    assert_eq!(started["user_code"], "WDJB-MJHT");
    assert_eq!(
        started["verification_uri"],
        "https://github.com/login/device"
    );
    assert_eq!(started["interval"], 5);
    assert_eq!(started["expires_in"], 900);
    assert!(
        !started.to_string().contains("dc-secret-value"),
        "the provider's device code never reaches the caller: {started}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_device_authorizations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 1);
    // The device code is encrypted at rest and absent from the change log.
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE before_state::text LIKE '%dc-secret-value%'
            OR after_state::text LIKE '%dc-secret-value%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(leaked, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn polling_waits_for_the_operator_then_creates_the_connection_once(pool: PgPool) {
    let provider = Provider::new(pool.clone()).await;
    provider.device_code_is_issued().await;
    let (_, started) = provider.start_device().await;
    let id = started["id"].as_str().unwrap().to_owned();

    // Too early: answered without asking the provider.
    let (status, early) = provider.poll(&id).await;
    assert_eq!(status, StatusCode::OK, "{early}");
    assert_eq!(early["status"], "pending");
    assert_eq!(early["interval"], 5);
    assert!(
        provider
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.url.path() != "/login/oauth/access_token")
    );

    // The operator has not agreed yet.
    provider.interval_passes().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .and(body_string_contains("device_code=dc-secret-value"))
        .and(body_string_contains(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code",
        ))
        .and(header("accept", "application/json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "authorization_pending"})),
        )
        .up_to_n_times(1)
        .mount(&provider.server)
        .await;
    let (_, waiting) = provider.poll(&id).await;
    assert_eq!(waiting["status"], "pending");

    // The provider asks to slow down.
    provider.interval_passes().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "slow_down", "interval": 10})),
        )
        .up_to_n_times(1)
        .mount(&provider.server)
        .await;
    let (_, slowed) = provider.poll(&id).await;
    assert_eq!(slowed["status"], "slow_down");
    assert_eq!(slowed["interval"], 10);

    // The operator agrees.
    provider.interval_passes().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "gho_device_token", "token_type": "bearer",
        })))
        .mount(&provider.server)
        .await;
    let (status, done) = provider.poll(&id).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "completed");
    assert_eq!(done["connection"]["auth_method"], "o_auth");
    assert_eq!(done["connection"]["name"], "terminal");
    assert!(!done.to_string().contains("gho_device_token"), "{done}");

    // The authorization is gone: a second poll cannot make a second connection.
    let (status, again) = provider.poll(&id).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{again}");
    let (_, connections) = get(&provider.app, "/v1/connections?provider=github").await;
    let oauth: Vec<_> = connections["connections"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|connection| connection["name"] == "terminal")
        .collect();
    assert_eq!(oauth.len(), 1);
    let secrets: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_device_authorizations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(secrets, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_refused_device_authorization_ends_with_a_reason_the_operator_can_act_on(pool: PgPool) {
    let provider = Provider::new(pool.clone()).await;
    provider.device_code_is_issued().await;
    let (_, started) = provider.start_device().await;
    let id = started["id"].as_str().unwrap().to_owned();
    provider.interval_passes().await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "access_denied"})))
        .mount(&provider.server)
        .await;

    let (status, error) = provider.poll(&id).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error["message"].as_str().unwrap().contains("refused"));
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_device_authorizations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, 0, "a code that can never succeed is not kept");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_app_without_the_device_flow_says_to_enable_it(pool: PgPool) {
    let provider = Provider::new(pool).await;
    Mock::given(method("POST"))
        .and(path("/login/device/code"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "device_flow_disabled"})),
        )
        .mount(&provider.server)
        .await;

    let (status, error) = provider.start_device().await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error["message"].as_str().unwrap().contains("enable it"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_unknown_or_expired_device_authorization_cannot_be_polled(pool: PgPool) {
    let provider = Provider::new(pool.clone()).await;
    provider.device_code_is_issued().await;
    let (_, started) = provider.start_device().await;
    let id = started["id"].as_str().unwrap().to_owned();

    let (status, _) = provider.poll(&Uuid::new_v4().to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    sqlx::query("UPDATE oauth_device_authorizations SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = provider.poll(&id).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn agents_cannot_start_or_poll_an_authorization(pool: PgPool) {
    let provider = Provider::new(pool).await;
    let (_, project) = post(
        &provider.app,
        "/v1/projects",
        Some("project"),
        project_body("alpha"),
    )
    .await;
    let (_, token) = agent_token(&provider.app, project["id"].as_str().unwrap(), "holder").await;

    for (route, body) in [
        (
            "/v1/connections/oauth/device",
            json!({"owner": Provider::owner(), "provider": "github", "name": "x"}),
        ),
        (
            "/v1/connections/oauth/device/poll",
            json!({"id": Uuid::new_v4()}),
        ),
        (
            "/v1/connections/oauth/complete",
            json!({"state": "s", "code": "c"}),
        ),
    ] {
        let (status, _) = post_as(&provider.app, &token, route, "key", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
    }
    assert!(
        provider
            .server
            .received_requests()
            .await
            .unwrap()
            .is_empty()
    );
}
