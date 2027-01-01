//! Token exchange, agent keys, events, and the import, through the routes and
//! against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use chrono::Utc;
use magentos_auth_token::{AccessClaims, TokenKind};
use magentos_contracts::{EventEnvelope, Mrn};
use magentos_identity::{
    AppState, events,
    import::import_control_plane,
    keys::{KeyPolicy, KeyRing},
    router,
    secrets::SecretBox,
    token::OperatorToken,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ISSUER: &str = "http://127.0.0.1:8080/identity";
const OPERATOR_TOKEN: &str = "operator-token-of-at-least-32-characters";
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

struct Service {
    app: Router,
    state: AppState,
    pool: PgPool,
}

async fn service(pool: &PgPool, operator_token: Option<&str>) -> Service {
    let secrets = SecretBox::from_base64(ROOT_KEY, "v1".to_owned()).unwrap();
    let policy = KeyPolicy::new(
        Duration::from_secs(30 * 24 * 60 * 60),
        Duration::from_secs(300),
    );
    let keys = Arc::new(KeyRing::load(pool.clone(), secrets, policy).await.unwrap());
    let state = AppState::new(
        pool.clone(),
        keys,
        ISSUER.to_owned(),
        Duration::from_secs(300),
        operator_token.map(OperatorToken::new),
    );
    Service {
        app: router(state.clone()),
        state,
        pool: pool.clone(),
    }
}

impl Service {
    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn exchange(&self, credential: &str) -> (StatusCode, Value) {
        let form = format!(
            "grant_type={}&subject_token={}&subject_token_type={}",
            "urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Atoken-exchange",
            credential,
            "urn%3Aietf%3Aparams%3Aoauth%3Atoken-type%3Aaccess_token",
        );
        self.send(
            Request::post("/identity/v1/token")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(form))
                .unwrap(),
        )
        .await
    }

    async fn claims(&self, access_token: &str) -> AccessClaims {
        self.state.verifier.verify(access_token).await.unwrap()
    }

    async fn operator(&self) -> String {
        let (status, body) = self.exchange(OPERATOR_TOKEN).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["access_token"].as_str().unwrap().to_owned()
    }

    async fn issue_key(
        &self,
        bearer: &str,
        agent: Uuid,
        key: &str,
        body: &str,
    ) -> (StatusCode, Value) {
        self.send(
            Request::post(format!("/identity/v1/agents/{agent}/tokens"))
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .header("idempotency-key", key)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
    }

    async fn event(&self, event_type: &str, aggregate: &str, id: Uuid, data: Value) -> bool {
        let position: i64 = sqlx::query_scalar("SELECT count(*) + 1 FROM consumed_events")
            .fetch_one(&self.pool)
            .await
            .unwrap();
        let envelope = EventEnvelope::new(position, event_type, aggregate, id, 1, Utc::now(), data);
        events::apply(&self.pool, &envelope).await.unwrap()
    }

    async fn agent_event(&self, event_type: &str, agent: Uuid, project: Uuid, disabled: bool) {
        let data = json!({
            "actor": null,
            "id": agent,
            "mrn": Mrn::new("agent", agent),
            "project_id": project,
            "name": "claude",
            "created_at": Utc::now(),
            "disabled_at": disabled.then(Utc::now),
        });
        assert!(self.event(event_type, "agent", agent, data).await);
    }
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_operator_token_exchanges_for_an_operator_access_token(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;

    let (status, body) = service.exchange(OPERATOR_TOKEN).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["expires_in"], 300);
    let claims = service.claims(body["access_token"].as_str().unwrap()).await;
    assert_eq!(claims.kind, TokenKind::Operator);
    assert_eq!(claims.sub, "mrn:io.magentos:operator");
    assert_eq!(claims.iss, ISSUER);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn an_unknown_credential_or_grant_is_refused_in_oauth_terms(pool: PgPool) {
    let service = service(&pool, None).await;

    let (status, body) = service.exchange(OPERATOR_TOKEN).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_request");

    let (status, body) = service
        .send(
            Request::post("/identity/v1/token")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("grant_type=password"))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "unsupported_grant_type");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn an_agent_key_exchanges_until_its_agent_is_disabled(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;
    let operator = service.operator().await;
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());

    // Unknown to the identity service until the control plane says so.
    let (status, body) = service.issue_key(&operator, agent, "k1", "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "AGENT_UNKNOWN");

    service
        .agent_event("io.magentos.agent.created.v1", agent, project, false)
        .await;
    let (status, issued) = service.issue_key(&operator, agent, "k2", "").await;
    assert_eq!(status, StatusCode::CREATED, "{issued}");
    let key = issued["token"].as_str().unwrap().to_owned();

    let (status, body) = service.exchange(&key).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let claims = service.claims(body["access_token"].as_str().unwrap()).await;
    assert_eq!(claims.kind, TokenKind::Agent);
    assert_eq!(claims.subject_id(), Some(agent));
    assert_eq!(claims.project.map(|project| project.0), Some(project));
    assert_eq!(
        claims.sid.map(|sid| sid.to_string()),
        issued["id"].as_str().map(str::to_owned)
    );

    service
        .agent_event("io.magentos.agent.disabled.v1", agent, project, true)
        .await;
    let (status, _) = service.exchange(&key).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_revoked_key_or_a_deleted_project_exchanges_for_nothing(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;
    let operator = service.operator().await;
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());
    service
        .agent_event("io.magentos.agent.created.v1", agent, project, false)
        .await;
    let (_, first) = service.issue_key(&operator, agent, "k1", "").await;
    let (_, second) = service.issue_key(&operator, agent, "k2", "").await;

    let (status, revoked) = service
        .send(
            Request::delete(format!(
                "/identity/v1/agent-tokens/{}",
                first["id"].as_str().unwrap()
            ))
            .header(header::AUTHORIZATION, format!("Bearer {operator}"))
            .header("idempotency-key", "r1")
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert!(revoked["revoked_at"].is_string());
    let (status, _) = service.exchange(first["token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = service.exchange(second["token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);

    assert!(
        service
            .event(
                "io.magentos.resource.deleted.v1",
                "project",
                project,
                json!({})
            )
            .await
    );
    let (status, _) = service.exchange(second["token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_redelivered_event_changes_nothing(pool: PgPool) {
    let service = service(&pool, None).await;
    let agent = Uuid::new_v4();
    let envelope = EventEnvelope::new(
        7,
        "io.magentos.agent.created.v1",
        "agent",
        agent,
        1,
        Utc::now(),
        json!({ "id": agent, "project_id": Uuid::new_v4(), "disabled_at": null }),
    );

    assert!(events::apply(&pool, &envelope).await.unwrap());
    assert!(!events::apply(&pool, &envelope).await.unwrap());
    let unrelated = EventEnvelope::new(
        8,
        "io.magentos.task.created.v1",
        "task",
        Uuid::new_v4(),
        1,
        Utc::now(),
        json!({}),
    );
    assert!(!events::apply(&service.pool, &unrelated).await.unwrap());
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn issuing_a_key_replays_without_the_secret_and_refuses_other_requests(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;
    let operator = service.operator().await;
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());
    service
        .agent_event("io.magentos.agent.created.v1", agent, project, false)
        .await;

    let (_, first) = service.issue_key(&operator, agent, "same", "").await;
    let (status, replay) = service.issue_key(&operator, agent, "same", "").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay["id"], first["id"]);
    assert!(first["token"].is_string());
    assert!(replay["token"].is_null());

    let (status, body) = service
        .issue_key(&operator, agent, "same", r#"{"expires_in_seconds": 60}"#)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "IDEMPOTENCY_KEY_REUSED");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn only_the_operator_manages_keys_and_the_log_never_shows_a_hash(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;
    let operator = service.operator().await;
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());
    service
        .agent_event("io.magentos.agent.created.v1", agent, project, false)
        .await;
    let (_, issued) = service.issue_key(&operator, agent, "k1", "").await;
    let (_, body) = service.exchange(issued["token"].as_str().unwrap()).await;
    let agent_token = body["access_token"].as_str().unwrap();

    let (status, _) = service.issue_key(agent_token, agent, "k2", "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = service.issue_key("not-a-token", agent, "k3", "").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The operator token itself is accepted too, as a console sends it.
    let (status, body) = service.issue_key(OPERATOR_TOKEN, agent, "k4", "").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let logged: Vec<(Option<String>, Value)> =
        sqlx::query_as("SELECT actor, after_state FROM change_log WHERE table_name = 'agent_keys'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(logged.len(), 2);
    assert_eq!(logged[0].0.as_deref(), Some("mrn:io.magentos:operator"));
    assert!(logged[0].1.get("key_hash").is_none());
    assert!(logged[0].1.get("prefix").is_some());
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_import_keeps_every_issued_key_working(pool: PgPool) {
    let service = service(&pool, None).await;
    // A stand-in for the control plane's tables, in a schema of this database.
    sqlx::query("CREATE SCHEMA control_plane")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE control_plane.agents (
             id UUID PRIMARY KEY, project_id UUID NOT NULL, name TEXT NOT NULL DEFAULT 'agent',
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(), disabled_at TIMESTAMPTZ,
             owner_id UUID)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE control_plane.agent_tokens (
             id UUID PRIMARY KEY, agent_id UUID NOT NULL, prefix TEXT NOT NULL,
             token_hash TEXT NOT NULL, created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             expires_at TIMESTAMPTZ, revoked_at TIMESTAMPTZ)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE control_plane.users (
             id UUID PRIMARY KEY, name TEXT NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now())",
    )
    .execute(&pool)
    .await
    .unwrap();
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO control_plane.users (id, name) VALUES ($1, 'Alice')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());
    let key = format!("mag_Abcdefgh_{}", "x".repeat(32));
    sqlx::query("INSERT INTO control_plane.agents (id, project_id) VALUES ($1, $2)")
        .bind(agent)
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO control_plane.agent_tokens (id, agent_id, prefix, token_hash)
         VALUES ($1, $2, 'Abcdefgh', encode(sha256(convert_to($3, 'UTF8')), 'hex'))",
    )
    .bind(Uuid::new_v4())
    .bind(agent)
    .bind(&key)
    .execute(&pool)
    .await
    .unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut source = url::Url::parse(&std::env::var("DATABASE_URL").unwrap()).unwrap();
    source.set_path(&database);
    source.set_query(Some("options=-c%20search_path%3Dcontrol_plane"));

    let first = import_control_plane(&pool, source.as_str()).await.unwrap();
    let again = import_control_plane(&pool, source.as_str()).await.unwrap();

    assert_eq!((first.agents, first.keys, first.users), (1, 1, 1));
    assert_eq!((again.agents, again.keys, again.users), (1, 0, 0));
    // The user is an invited account without an email, announced once.
    let account: (String, Option<String>, String) =
        sqlx::query_as("SELECT display_name, email, status FROM accounts WHERE user_id = $1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(account, ("Alice".to_owned(), None, "invited".to_owned()));
    let announced: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE aggregate_id = $1")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(announced, 1);
    let (status, body) = service.exchange(&key).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let claims = service.claims(body["access_token"].as_str().unwrap()).await;
    assert_eq!(claims.subject_id(), Some(agent));
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_service_key_exchanges_for_a_token_of_its_scopes_until_revoked(pool: PgPool) {
    let service = service(&pool, Some(OPERATOR_TOKEN)).await;
    let operator = service.operator().await;
    let issue = |bearer: String, key: &'static str, body: Value| {
        let service = &service;
        async move {
            service
                .send(
                    Request::post("/identity/v1/service-keys")
                        .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                        .header("idempotency-key", key)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
        }
    };
    let request = json!({"name": "placement-planner", "scopes": ["io.magentos.analytics.read"]});
    let (status, issued) = issue(operator.clone(), "s1", request.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{issued}");
    let key = issued["token"].as_str().unwrap().to_owned();
    assert!(key.starts_with("mags_"));
    let (_, replayed) = issue(operator.clone(), "s1", request.clone()).await;
    assert_eq!(replayed["id"], issued["id"]);
    assert!(replayed.get("token").is_none(), "the secret is shown once");
    let (status, _) = issue(operator.clone(), "s2", json!({"name": "x", "scopes": []})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = service.exchange(&key).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["access_token"].as_str().unwrap().to_owned();
    let claims = service.claims(&token).await;
    assert_eq!(claims.kind, TokenKind::Service);
    assert!(claims.has_scope("io.magentos.analytics.read"));
    assert_eq!(
        claims.subject_id().map(|id| id.to_string()),
        issued["id"].as_str().map(str::to_owned)
    );

    // A service token manages nothing.
    let (status, _) = issue(token, "s3", request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, listed) = service
        .send(
            Request::get("/identity/v1/service-keys")
                .header(header::AUTHORIZATION, format!("Bearer {operator}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["keys"].as_array().unwrap().len(), 1);
    assert!(listed["keys"][0].get("token").is_none());

    let (status, revoked) = service
        .send(
            Request::delete(format!(
                "/identity/v1/service-keys/{}",
                issued["id"].as_str().unwrap()
            ))
            .header(header::AUTHORIZATION, format!("Bearer {operator}"))
            .header("idempotency-key", "r1")
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    let (status, _) = service.exchange(&key).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a revoked key exchanges for nothing"
    );

    let hashes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE table_name = 'service_keys'
           AND (after_state ? 'key_hash' OR before_state ? 'key_hash')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(hashes, 0, "the log never shows a hash");
}
