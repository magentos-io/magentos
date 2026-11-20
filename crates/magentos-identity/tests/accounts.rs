//! Accounts through the routes, the events they queue, and what the control
//! plane's deletions do to them, against a real PostgreSQL.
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
use magentos_contracts::{EventEnvelope, IDENTITY_EVENT_SOURCE};
use magentos_identity::{
    AppState, events,
    keys::{KeyPolicy, KeyRing},
    publish, router,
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

async fn service(pool: &PgPool) -> Router {
    let secrets = SecretBox::from_base64(ROOT_KEY, "v1".to_owned()).unwrap();
    let policy = KeyPolicy::new(
        Duration::from_secs(30 * 24 * 60 * 60),
        Duration::from_secs(300),
    );
    let keys = Arc::new(KeyRing::load(pool.clone(), secrets, policy).await.unwrap());
    router(AppState::new(
        pool.clone(),
        keys,
        ISSUER.to_owned(),
        Duration::from_secs(300),
        Some(OperatorToken::new(OPERATOR_TOKEN)),
    ))
}

async fn send(
    app: &Router,
    method: &str,
    path: &str,
    key: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {OPERATOR_TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json");
    if !key.is_empty() {
        request = request.header("idempotency-key", key);
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// The queued events: type, sequence, and status in the payload.
async fn outbox(pool: &PgPool) -> Vec<(String, i64, String)> {
    sqlx::query_as::<_, (String, i64, Value)>(
        "SELECT event_type, sequence, payload FROM outbox ORDER BY position",
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|(event, sequence, payload)| {
        (
            event,
            sequence,
            payload["status"].as_str().unwrap().to_owned(),
        )
    })
    .collect()
}

#[sqlx::test(migrations = "../../migrations/identity")]
async fn an_invitation_creates_an_account_and_tells_the_control_plane(pool: PgPool) {
    let app = service(&pool).await;
    let invite = json!({"email": "  Alice@Example.com ", "display_name": "Alice"});

    let (status, account) = send(&app, "POST", "/identity/v1/users", "k1", invite.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    assert_eq!(account["email"], "alice@example.com");
    assert_eq!(account["status"], "invited");
    let id = account["id"].as_str().unwrap();
    assert_eq!(account["mrn"], format!("mrn:io.magentos:user:{id}"));

    // A retry replays the account; the same key for another request is refused.
    let (status, replay) = send(&app, "POST", "/identity/v1/users", "k1", invite).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, account);
    let other = json!({"email": "bob@example.com", "display_name": "Bob"});
    let (status, body) = send(&app, "POST", "/identity/v1/users", "k1", other).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_KEY_REUSED"))
    );

    assert_eq!(
        outbox(&pool).await,
        [(
            "io.magentos.account.provisioned.v1".to_owned(),
            1,
            "invited".to_owned()
        )]
    );
    let (status, listed) = send(&app, "GET", "/identity/v1/users", "", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["accounts"], json!([account]));
}

#[sqlx::test(migrations = "../../migrations/identity")]
async fn an_email_belongs_to_one_account_and_must_look_like_one(pool: PgPool) {
    let app = service(&pool).await;
    let alice = json!({"email": "alice@example.com", "display_name": "Alice"});
    assert_eq!(
        send(&app, "POST", "/identity/v1/users", "a", alice).await.0,
        StatusCode::CREATED
    );

    let again = json!({"email": "ALICE@example.com", "display_name": "Alice 2"});
    let (status, body) = send(&app, "POST", "/identity/v1/users", "b", again).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("EMAIL_TAKEN"))
    );

    for invalid in [
        json!({"email": "alice", "display_name": "Alice"}),
        json!({"email": "carol@example.com", "display_name": " "}),
        json!({"email": "carol@example.com"}),
        json!({"email": "carol@example.com", "display_name": "C", "role": "admin"}),
    ] {
        let (status, body) = send(&app, "POST", "/identity/v1/users", "c", invalid.clone()).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("VALIDATION_FAILED")),
            "{invalid}"
        );
    }
    assert_eq!(outbox(&pool).await.len(), 1);
}

#[sqlx::test(migrations = "../../migrations/identity")]
async fn each_change_is_the_next_event_of_the_account(pool: PgPool) {
    let app = service(&pool).await;
    let invite = json!({"email": "alice@example.com", "display_name": "Alice"});
    let (_, account) = send(&app, "POST", "/identity/v1/users", "a", invite).await;
    let path = format!("/identity/v1/users/{}", account["id"].as_str().unwrap());

    let (status, renamed) = send(
        &app,
        "PATCH",
        &path,
        "b",
        json!({"display_name": "Alice A."}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["display_name"], "Alice A.");
    assert_eq!(renamed["email"], "alice@example.com");

    let (status, disabled) = send(&app, "POST", &format!("{path}/disable"), "c", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["status"], "disabled");
    let (_, again) = send(&app, "POST", &format!("{path}/disable"), "d", Value::Null).await;
    assert_eq!(again["disabled_at"], disabled["disabled_at"]);

    assert_eq!(
        outbox(&pool).await,
        [
            (
                "io.magentos.account.provisioned.v1".to_owned(),
                1,
                "invited".to_owned()
            ),
            (
                "io.magentos.account.updated.v1".to_owned(),
                2,
                "invited".to_owned()
            ),
            (
                "io.magentos.account.disabled.v1".to_owned(),
                3,
                "disabled".to_owned()
            ),
            (
                "io.magentos.account.disabled.v1".to_owned(),
                4,
                "disabled".to_owned()
            ),
        ]
    );

    // The change log names the operator, and the operation.
    let logged: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT actor, operation FROM change_log WHERE table_name = 'accounts' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(logged.len(), 3);
    assert_eq!(logged[0].0.as_deref(), Some("mrn:io.magentos:operator"));
    assert_eq!(logged[1].1.as_deref(), Some("accounts.update"));

    let (status, _) = send(
        &app,
        "PATCH",
        &format!("/identity/v1/users/{}", Uuid::new_v4()),
        "e",
        json!({"display_name": "Nobody"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations/identity")]
async fn a_user_the_control_plane_deletes_has_no_account_any_more(pool: PgPool) {
    let app = service(&pool).await;
    let invite = json!({"email": "alice@example.com", "display_name": "Alice"});
    let (_, account) = send(&app, "POST", "/identity/v1/users", "a", invite).await;
    let id: Uuid = account["id"].as_str().unwrap().parse().unwrap();

    let deleted = EventEnvelope::new(
        41,
        "io.magentos.resource.deleted.v1",
        "user",
        id,
        2,
        Utc::now(),
        json!({}),
    );
    assert!(events::apply(&pool, &deleted).await.unwrap());

    let (status, _) = send(
        &app,
        "GET",
        &format!("/identity/v1/users/{id}"),
        "",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, listed) = send(&app, "GET", "/identity/v1/users", "", Value::Null).await;
    assert_eq!(listed["accounts"], json!([]));
}

#[test]
fn an_account_event_comes_from_the_identity_service_and_names_the_user() {
    let id = Uuid::new_v4();
    let envelope = publish::envelope(
        7,
        "io.magentos.account.provisioned.v1",
        "account",
        id,
        1,
        Utc::now(),
        json!({}),
    );

    assert_eq!(envelope.source, IDENTITY_EVENT_SOURCE);
    assert_eq!(envelope.id, "7");
    assert_eq!(envelope.subject, format!("mrn:io.magentos:user:{id}"));
    assert_eq!(envelope.aggregatetype, "account");
}
