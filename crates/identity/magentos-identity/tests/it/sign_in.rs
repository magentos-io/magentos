//! Signing in through an OIDC provider, end to end: a mock provider on a
//! loopback port, the service's routes, and a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Form, Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use magentos_auth_token::SigningKey;
use magentos_contracts::{AccountResponse, CreateAccountRequest};
use magentos_identity::{
    AppState, accounts,
    keys::{KeyPolicy, KeyRing},
    login::SignInPolicy,
    providers, router,
    secrets::SecretBox,
    sessions::SessionPolicy,
    token::OperatorToken,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use url::Url;

mod oauth;

const ISSUER: &str = "http://127.0.0.1:8080/identity";
const OPERATOR_TOKEN: &str = "operator-token-of-at-least-32-characters";
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const CLIENT_ID: &str = "magentos";
const CLIENT_REDIRECT: &str = "http://127.0.0.1:43210/callback";
const VERIFIER: &str = "a-pkce-verifier-of-at-least-forty-three-characters-long";

/// An OIDC provider: discovery, keys, and a token endpoint that answers each
/// code with the ID token claims a test registered for it.
struct MockProvider {
    issuer: String,
    key: SigningKey,
    codes: Mutex<HashMap<String, Value>>,
}

impl MockProvider {
    async fn start() -> Arc<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let provider = Arc::new(Self {
            issuer,
            key: SigningKey::generate("mock").unwrap(),
            codes: Mutex::default(),
        });
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/keys", get(keys))
            .route("/token", post(token))
            .with_state(provider.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        provider
    }

    /// The provider answers `code` with an ID token for `subject`.
    fn expect_code(&self, code: &str, subject: &str, email: &str, verified: bool, nonce: &str) {
        let now = Utc::now().timestamp();
        self.codes.lock().unwrap().insert(
            code.to_owned(),
            json!({
                "iss": self.issuer, "aud": CLIENT_ID, "sub": subject,
                "iat": now, "exp": now + 300, "nonce": nonce,
                "email": email, "email_verified": verified, "name": "Signed In",
            }),
        );
    }
}

async fn discovery(State(provider): State<Arc<MockProvider>>) -> Json<Value> {
    let issuer = &provider.issuer;
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/keys"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["EdDSA"],
    }))
}

async fn keys(State(provider): State<Arc<MockProvider>>) -> Json<Value> {
    Json(json!({"keys": [provider.key.public_jwk()]}))
}

async fn token(
    State(provider): State<Arc<MockProvider>>,
    Form(form): Form<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    let claims = form
        .get("code")
        .and_then(|code| provider.codes.lock().unwrap().remove(code));
    match claims {
        Some(claims) => (
            StatusCode::OK,
            Json(json!({
                "access_token": "provider-access-token",
                "token_type": "bearer",
                "expires_in": 300,
                "id_token": provider.key.sign(&claims).unwrap(),
            })),
        ),
        None => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        ),
    }
}

/// The service, signing in through `provider` as `mock` (invitations only)
/// and `mock-jit` (creating accounts), with `bootstrap` as administrators.
async fn service(pool: &PgPool, provider: &MockProvider, bootstrap: &[&str]) -> Router {
    service_with(pool, provider, bootstrap, false).await
}

/// [`service`], keeping the operator token working when `recovery` is set.
async fn service_with(
    pool: &PgPool,
    provider: &MockProvider,
    bootstrap: &[&str],
    recovery: bool,
) -> Router {
    let file = std::env::temp_dir().join(format!("providers-{}.toml", uuid::Uuid::new_v4()));
    std::fs::write(
        &file,
        format!(
            r#"
            [[providers]]
            slug = "mock"
            name = "Mock"
            issuer = "{issuer}"
            client_id = "{CLIENT_ID}"
            client_secret_env = "MOCK_CLIENT_SECRET"

            [[providers]]
            slug = "mock-jit"
            name = "Mock (JIT)"
            issuer = "{issuer}"
            client_id = "{CLIENT_ID}"
            provisioning = "jit"
            "#,
            issuer = provider.issuer
        ),
    )
    .unwrap();
    let providers = providers::load(pool, Some(&file), |variable| {
        (variable == "MOCK_CLIENT_SECRET").then(|| "client-secret".to_owned())
    })
    .await
    .unwrap();
    std::fs::remove_file(file).unwrap();

    let secrets = SecretBox::from_base64(ROOT_KEY, "v1".to_owned()).unwrap();
    let policy = KeyPolicy::new(
        Duration::from_secs(30 * 24 * 60 * 60),
        Duration::from_secs(300),
    );
    let keys = Arc::new(KeyRing::load(pool.clone(), secrets, policy).await.unwrap());
    let sign_in = SignInPolicy {
        callback: format!("{ISSUER}/v1/oidc/callback"),
        redirect_origins: vec![Url::parse(ISSUER).unwrap().origin()],
        bootstrap_admins: bootstrap.iter().map(|email| (*email).to_owned()).collect(),
        sessions: SessionPolicy {
            idle_timeout: chrono::Duration::days(14),
            max_lifetime: chrono::Duration::days(90),
        },
        oauth_resources: vec!["https://mcp.example.test/mcp".to_owned()],
    };
    router(
        AppState::new(
            pool.clone(),
            keys,
            ISSUER.to_owned(),
            Duration::from_secs(300),
            Some(OperatorToken::new(OPERATOR_TOKEN)),
        )
        .with_sign_in(providers, sign_in)
        .with_operator_recovery(recovery),
    )
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Option<Url>, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|location| Url::parse(location.to_str().unwrap()).unwrap());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
    (status, location, body)
}

fn get_request(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

fn form(path: &str, pairs: &[(&str, &str)]) -> Request<Body> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    Request::post(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

fn query(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn challenge() -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()))
}

/// Starts a sign-in through `slug`, has the provider vouch for `subject`,
/// and returns where the service sent the browser back to.
async fn sign_in_at(
    app: &Router,
    provider: &MockProvider,
    slug: &str,
    subject: &str,
    email: &str,
    verified: bool,
) -> Url {
    let start = format!(
        "/identity/v1/login/{slug}?redirect_uri={}&code_challenge={}&code_challenge_method=S256&state=client-state",
        url::form_urlencoded::byte_serialize(CLIENT_REDIRECT.as_bytes()).collect::<String>(),
        challenge(),
    );
    let (status, location, body) = call(app, get_request(&start)).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let authorize = location.unwrap();
    assert!(
        authorize
            .as_str()
            .starts_with(&format!("{}/authorize", provider.issuer))
    );
    assert_eq!(query(&authorize, "client_id").as_deref(), Some(CLIENT_ID));
    assert_eq!(
        query(&authorize, "redirect_uri").as_deref(),
        Some("http://127.0.0.1:8080/identity/v1/oidc/callback")
    );
    assert_eq!(
        query(&authorize, "code_challenge_method").as_deref(),
        Some("S256")
    );
    let state = query(&authorize, "state").unwrap();
    let nonce = query(&authorize, "nonce").unwrap();

    let code = format!("provider-code-{subject}");
    provider.expect_code(&code, subject, email, verified, &nonce);
    let (status, location, body) = call(
        app,
        get_request(&format!(
            "/identity/v1/oidc/callback?code={code}&state={state}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let back = location.unwrap();
    assert!(back.as_str().starts_with(CLIENT_REDIRECT), "{back}");
    assert_eq!(query(&back, "state").as_deref(), Some("client-state"));
    back
}

async fn redeem(app: &Router, code: &str) -> (StatusCode, Value) {
    let (status, _, body) = call(
        app,
        form(
            "/identity/v1/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", VERIFIER),
                ("redirect_uri", CLIENT_REDIRECT),
            ],
        ),
    )
    .await;
    (status, body)
}

async fn refresh(app: &Router, token: &str) -> (StatusCode, Value) {
    let (status, _, body) = call(
        app,
        form(
            "/identity/v1/token",
            &[("grant_type", "refresh_token"), ("refresh_token", token)],
        ),
    )
    .await;
    (status, body)
}

/// Makes the last refresh of every session `seconds` old.
async fn age_refresh(pool: &PgPool, seconds: i32) {
    sqlx::query("UPDATE sessions SET refreshed_at = now() - make_interval(secs => $1)")
        .bind(f64::from(seconds))
        .execute(pool)
        .await
        .unwrap();
}

/// The claims of an access token, unverified: the service signed it.
fn claims(access_token: &str) -> Value {
    let payload = access_token.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
}

/// Invites `email`, as an administrator would through the routes.
async fn invite(pool: &PgPool, email: &str) -> AccountResponse {
    let request = CreateAccountRequest {
        email: email.to_owned(),
        display_name: "Invited".to_owned(),
    };
    accounts::create_account(pool, &request, None, &format!("invite-{email}"))
        .await
        .unwrap()
}

async fn account(pool: &PgPool, email: &str) -> (String, String) {
    sqlx::query_as("SELECT status, instance_role FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn an_invited_person_signs_in_and_keeps_a_rotating_session(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let (status, _, listed) = call(&app, get_request("/identity/v1/providers")).await;
    assert_eq!(status, StatusCode::OK);
    let slugs: Vec<_> = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, ["mock", "mock-jit"]);

    let invited = invite(&pool, "alice@example.com").await;
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "alice-sub",
        "Alice@Example.com",
        true,
    )
    .await;
    let code = query(&back, "code").expect("a one-time code");
    assert!(code.starts_with("mic_"));
    assert_eq!(
        account(&pool, "alice@example.com").await,
        ("active".to_owned(), "member".to_owned())
    );

    let (status, tokens) = redeem(&app, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let access = claims(tokens["access_token"].as_str().unwrap());
    assert_eq!(access["kind"], "user");
    assert_eq!(access["sub"], invited.mrn.as_str());
    assert_eq!(access["instance_role"], "member");
    assert_eq!(access["idp"], listed["providers"][0]["id"]);
    let first = tokens["refresh_token"].as_str().unwrap().to_owned();
    assert!(first.starts_with("mis_"));

    // The code is spent.
    let (status, error) = redeem(&app, &code).await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );

    // Each refresh replaces the session token.
    let (status, tokens) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let second = tokens["refresh_token"].as_str().unwrap().to_owned();
    assert_ne!(first, second);
    assert_eq!(
        claims(tokens["access_token"].as_str().unwrap())["sid"],
        access["sid"]
    );

    // The replaced token coming back after the grace means it was copied:
    // the session ends.
    age_refresh(&pool, 60).await;
    let (status, _) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, error) = refresh(&app, &second).await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );

    // A second sign-in links to the same account by subject, whatever the
    // email says now.
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "alice-sub",
        "new@example.com",
        false,
    )
    .await;
    let (status, tokens) = redeem(&app, &query(&back, "code").unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert_eq!(
        claims(tokens["access_token"].as_str().unwrap())["sub"],
        invited.mrn.as_str()
    );

    // Logging out ends that session.
    let session = tokens["refresh_token"].as_str().unwrap();
    let (status, _, _) = call(
        &app,
        form("/identity/v1/logout", &[("refresh_token", session)]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = refresh(&app, session).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let hidden: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log
         WHERE table_name = 'sessions'
           AND (after_state ? 'token_hash' OR after_state ? 'previous_token_hash'
                OR before_state ? 'token_hash')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(hidden, 0, "the change log keeps no session token hash");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_token_replaced_a_moment_ago_still_refreshes_without_ending_the_session(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    invite(&pool, "dave@example.com").await;
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "dave-sub",
        "dave@example.com",
        true,
    )
    .await;
    let (status, tokens) = redeem(&app, &query(&back, "code").unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let first = tokens["refresh_token"].as_str().unwrap().to_owned();

    let (status, tokens) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let second = tokens["refresh_token"].as_str().unwrap().to_owned();

    // A second tab with the same token, at the same moment: it gets an access
    // token and no new session token, so the current one stays current.
    let (status, again) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert!(again["access_token"].as_str().is_some());
    assert!(again["refresh_token"].is_null(), "{again}");
    let (status, tokens) = refresh(&app, &second).await;
    assert_eq!(status, StatusCode::OK, "the session lives on: {tokens}");

    // Late, the same replay is a copy and ends the session.
    let third = tokens["refresh_token"].as_str().unwrap().to_owned();
    age_refresh(&pool, 60).await;
    let (status, _) = refresh(&app, &second).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = refresh(&app, &third).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn only_invited_or_provisioned_people_sign_in(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &["carol@example.com"]).await;
    let refused = |back: &Url| {
        assert_eq!(query(back, "code"), None);
        assert_eq!(query(back, "error").as_deref(), Some("access_denied"));
        query(back, "error_description").unwrap()
    };

    // Nobody invited them.
    let back = sign_in_at(&app, &provider, "mock", "eve-sub", "eve@example.com", true).await;
    assert!(refused(&back).contains("no invitation"));

    // An invitation is claimed only with an email the provider verified.
    invite(&pool, "dave@example.com").await;
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "dave-sub",
        "dave@example.com",
        false,
    )
    .await;
    assert!(refused(&back).contains("verified email"));

    // A bootstrap admin needs no invitation, but still a verified email.
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "carol-sub",
        "carol@example.com",
        false,
    )
    .await;
    assert!(refused(&back).contains("verified email"));
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "carol-sub",
        "carol@example.com",
        true,
    )
    .await;
    let (status, tokens) = redeem(&app, &query(&back, "code").unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert_eq!(
        claims(tokens["access_token"].as_str().unwrap())["instance_role"],
        "admin"
    );
    assert_eq!(
        account(&pool, "carol@example.com").await,
        ("active".to_owned(), "admin".to_owned())
    );
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM outbox WHERE payload->>'email' = 'carol@example.com' ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            "io.magentos.account.provisioned.v1",
            "io.magentos.account.updated.v1"
        ]
    );

    // A provider that creates accounts does, for members.
    let back = sign_in_at(
        &app,
        &provider,
        "mock-jit",
        "eve-sub",
        "eve@example.com",
        true,
    )
    .await;
    let (status, tokens) = redeem(&app, &query(&back, "code").unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert_eq!(
        account(&pool, "eve@example.com").await,
        ("active".to_owned(), "member".to_owned())
    );

    // An account is reached only through the identity it was linked to: the
    // same email at another provider is refused.
    let back = sign_in_at(
        &app,
        &provider,
        "mock-jit",
        "other-sub",
        "carol@example.com",
        true,
    )
    .await;
    assert!(refused(&back).contains("another identity"));
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn disabling_an_account_ends_its_sessions(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let invited = invite(&pool, "frank@example.com").await;
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "frank-sub",
        "frank@example.com",
        true,
    )
    .await;
    let (_, tokens) = redeem(&app, &query(&back, "code").unwrap()).await;
    let session = tokens["refresh_token"].as_str().unwrap();

    accounts::disable_account(&pool, invited.id, None, "disable-frank")
        .await
        .unwrap();

    let (status, _) = refresh(&app, session).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "frank-sub",
        "frank@example.com",
        true,
    )
    .await;
    assert_eq!(query(&back, "error").as_deref(), Some("access_denied"));
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_sign_in_is_bound_to_its_client_and_its_nonce(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    invite(&pool, "grace@example.com").await;

    // Codes go only to loopback or the service's own origin.
    for redirect in [
        "https://evil.example.com/callback",
        "http://127.0.0.1:43210/callback#fragment",
    ] {
        let path = format!(
            "/identity/v1/login/mock?redirect_uri={}&code_challenge={}",
            url::form_urlencoded::byte_serialize(redirect.as_bytes()).collect::<String>(),
            challenge()
        );
        let (status, location, _) = call(&app, get_request(&path)).await;
        assert_eq!(
            (status, location),
            (StatusCode::BAD_REQUEST, None),
            "{redirect}"
        );
    }
    let (status, _, _) = call(
        &app,
        get_request(&format!(
            "/identity/v1/login/nobody?redirect_uri={CLIENT_REDIRECT}&code_challenge={}",
            challenge()
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An ID token for another sign-in's nonce is refused.
    let start = format!(
        "/identity/v1/login/mock?redirect_uri={CLIENT_REDIRECT}&code_challenge={}",
        challenge()
    );
    let (_, location, _) = call(&app, get_request(&start)).await;
    let state = query(&location.unwrap(), "state").unwrap();
    provider.expect_code(
        "replayed",
        "grace-sub",
        "grace@example.com",
        true,
        "another-nonce",
    );
    let (status, location, _) = call(
        &app,
        get_request(&format!(
            "/identity/v1/oidc/callback?code=replayed&state={state}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        query(&location.unwrap(), "error").as_deref(),
        Some("access_denied")
    );
    // The state is spent with it.
    let (status, _, _) = call(
        &app,
        get_request(&format!(
            "/identity/v1/oidc/callback?code=replayed&state={state}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The code needs the verifier of the challenge, and is spent by a wrong one.
    let back = sign_in_at(
        &app,
        &provider,
        "mock",
        "grace-sub",
        "grace@example.com",
        true,
    )
    .await;
    let code = query(&back, "code").unwrap();
    let (status, _, error) = call(
        &app,
        form(
            "/identity/v1/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                (
                    "code_verifier",
                    "a-wrong-verifier-of-at-least-forty-three-characters-long",
                ),
                ("redirect_uri", CLIENT_REDIRECT),
            ],
        ),
    )
    .await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );
    let (status, _) = redeem(&app, &code).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_operator_token_turns_off_once_people_sign_in(pool: PgPool) {
    let provider = MockProvider::start().await;
    let exchange = || {
        form(
            "/identity/v1/token",
            &[
                (
                    "grant_type",
                    "urn:ietf:params:oauth:grant-type:token-exchange",
                ),
                ("subject_token", OPERATOR_TOKEN),
            ],
        )
    };

    let app = service(&pool, &provider, &["root@example.com"]).await;
    let (status, _, error) = call(&app, exchange()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error["error_description"]
            .as_str()
            .unwrap()
            .contains("magentos login"),
        "{error}"
    );
    // Nor does it act as a raw credential on the management routes.
    let request = Request::get("/identity/v1/users")
        .header(header::AUTHORIZATION, format!("Bearer {OPERATOR_TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Administrators who signed in manage accounts instead; members do not.
    let invite_as = |token: &str| {
        Request::post("/identity/v1/users")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                "idempotency-key",
                format!("invite-by-{}", &token[token.len() - 8..]),
            )
            .body(Body::from(
                json!({"email": "henry@example.com", "display_name": "Henry"}).to_string(),
            ))
            .unwrap()
    };
    let back = sign_in_at(
        &app,
        &provider,
        "mock-jit",
        "ivy-sub",
        "ivy@example.com",
        true,
    )
    .await;
    let (_, member) = redeem(&app, &query(&back, "code").unwrap()).await;
    let (status, _, _) = call(&app, invite_as(member["access_token"].as_str().unwrap())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let back = sign_in_at(
        &app,
        &provider,
        "mock-jit",
        "root-sub",
        "root@example.com",
        true,
    )
    .await;
    let (_, admin) = redeem(&app, &query(&back, "code").unwrap()).await;
    let (status, _, account) = call(&app, invite_as(admin["access_token"].as_str().unwrap())).await;
    assert_eq!(status, StatusCode::CREATED, "{account}");

    // The recovery switch brings it back, marked as such.
    let app = service_with(&pool, &provider, &[], true).await;
    let (status, _, tokens) = call(&app, exchange()).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let access = claims(tokens["access_token"].as_str().unwrap());
    assert_eq!(
        (&access["kind"], &access["recovery"]),
        (&json!("operator"), &json!(true))
    );
}

/// Has the provider vouch for `subject` at the sign-in `authorize` started,
/// and returns what its callback answered.
async fn answer_at_provider(
    app: &Router,
    provider: &MockProvider,
    authorize: &Url,
    subject: &str,
    email: &str,
) -> (StatusCode, Option<Url>, Value) {
    let state = query(authorize, "state").unwrap();
    let code = format!("device-code-{subject}");
    provider.expect_code(
        &code,
        subject,
        email,
        true,
        &query(authorize, "nonce").unwrap(),
    );
    call(
        app,
        get_request(&format!(
            "/identity/v1/oidc/callback?code={code}&state={state}"
        )),
    )
    .await
}

async fn poll(app: &Router, pool: &PgPool, device_code: &str) -> (StatusCode, Value) {
    // The test does not wait out the interval between polls.
    sqlx::query("UPDATE device_authorizations SET last_polled_at = NULL")
        .execute(pool)
        .await
        .unwrap();
    let (status, _, body) = call(
        app,
        form(
            "/identity/v1/token",
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device_code),
            ],
        ),
    )
    .await;
    (status, body)
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_device_signs_in_through_a_browser_elsewhere(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let invited = invite(&pool, "judy@example.com").await;

    let (status, _, codes) = call(&app, form("/identity/v1/device/authorize", &[])).await;
    assert_eq!(status, StatusCode::OK, "{codes}");
    assert_eq!(codes["verification_uri"], format!("{ISSUER}/v1/device"));
    assert_eq!(codes["interval"], 5);
    let device_code = codes["device_code"].as_str().unwrap();
    let user_code = codes["user_code"].as_str().unwrap();
    assert_eq!(user_code.len(), 9);

    // The device waits, and is told to slow down when it polls too often.
    let (status, error) = poll(&app, &pool, device_code).await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("authorization_pending"))
    );
    let (_, _, error) = call(
        &app,
        form(
            "/identity/v1/token",
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device_code),
            ],
        ),
    )
    .await;
    assert_eq!(error["error"], "slow_down");

    // The person checks the code on the page, however they typed it.
    let typed = user_code.to_lowercase().replace('-', " ");
    let (status, _, page) = call(
        &app,
        get_request(&format!(
            "/identity/v1/device?user_code={}",
            typed.replace(' ', "+")
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page = page.as_str().unwrap();
    assert!(page.contains(user_code), "{page}");
    assert!(page.contains("action=\"device/login/mock\""), "{page}");

    // Only the page itself may approve: not a form posted from elsewhere.
    let mut request = form(
        "/identity/v1/device/login/mock",
        &[("user_code", user_code)],
    );
    request
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    let (status, location, _) = call(&app, request).await;
    assert_eq!((status, location), (StatusCode::FORBIDDEN, None));

    let mut request = form(
        "/identity/v1/device/login/mock",
        &[("user_code", user_code)],
    );
    request
        .headers_mut()
        .insert("sec-fetch-site", "same-origin".parse().unwrap());
    let (status, location, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, _, page) = answer_at_provider(
        &app,
        &provider,
        &location.unwrap(),
        "judy-sub",
        "judy@example.com",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.as_str().unwrap().contains("Device signed in"));

    // The device gets its tokens once.
    let (status, tokens) = poll(&app, &pool, device_code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let access = claims(tokens["access_token"].as_str().unwrap());
    assert_eq!(access["sub"], invited.mrn.as_str());
    assert!(
        tokens["refresh_token"]
            .as_str()
            .unwrap()
            .starts_with("mis_")
    );
    let (status, error) = poll(&app, &pool, device_code).await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );

    // The code was used: the page does not offer it again.
    let (status, _, _) = call(
        &app,
        get_request(&format!("/identity/v1/device?user_code={user_code}")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_refused_device_sign_in_tells_the_device_why(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let (_, _, codes) = call(&app, form("/identity/v1/device/authorize", &[])).await;
    let device_code = codes["device_code"].as_str().unwrap();
    let user_code = codes["user_code"].as_str().unwrap();

    let request = form(
        "/identity/v1/device/login/mock",
        &[("user_code", user_code)],
    );
    let (_, location, _) = call(&app, request).await;
    let (status, _, page) = answer_at_provider(
        &app,
        &provider,
        &location.unwrap(),
        "mallory-sub",
        "mallory@example.com",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(page.as_str().unwrap().contains("no invitation"));

    let (status, error) = poll(&app, &pool, device_code).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "access_denied");
    assert!(
        error["error_description"]
            .as_str()
            .unwrap()
            .contains("no invitation"),
        "{error}"
    );

    // A code that was never shown is refused, without saying more.
    let (status, error) = poll(&app, &pool, "mid_unknown").await;
    assert_eq!(
        (status, &error["error"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_grant"))
    );
}

/// The session cookie a response sets: its value, and its attributes.
fn set_cookie(response: &axum::response::Response) -> (String, String) {
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    let (pair, attributes) = cookie.split_once(';').unwrap();
    let value = pair.strip_prefix("magentos_session=").unwrap().to_owned();
    (value, attributes.trim().to_owned())
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_browser_keeps_its_session_in_an_http_only_cookie(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    invite(&pool, "kim@example.com").await;
    let back = sign_in_at(&app, &provider, "mock", "kim-sub", "kim@example.com", true).await;
    let in_cookie_mode = |mut request: Request<Body>| {
        request
            .headers_mut()
            .insert("x-magentos-session", "cookie".parse().unwrap());
        request
    };

    let redeem = in_cookie_mode(form(
        "/identity/v1/token",
        &[
            ("grant_type", "authorization_code"),
            ("code", &query(&back, "code").unwrap()),
            ("code_verifier", VERIFIER),
            ("redirect_uri", CLIENT_REDIRECT),
        ],
    ));
    let response = app.clone().oneshot(redeem).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (first, attributes) = set_cookie(&response);
    assert!(first.starts_with("mis_"));
    assert_eq!(
        attributes,
        "Path=/identity/v1; Max-Age=7776000; HttpOnly; SameSite=Strict"
    );
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let tokens: Value = serde_json::from_slice(&body).unwrap();
    assert!(tokens["access_token"].is_string());
    assert_eq!(tokens.get("refresh_token"), None, "the page never sees it");

    // The cookie refreshes, and is replaced.
    let mut renew = in_cookie_mode(form(
        "/identity/v1/token",
        &[("grant_type", "refresh_token")],
    ));
    renew.headers_mut().insert(
        header::COOKIE,
        format!("other=1; magentos_session={first}")
            .parse()
            .unwrap(),
    );
    let response = app.clone().oneshot(renew).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (second, _) = set_cookie(&response);
    assert_ne!(first, second);

    // Without the header, the cookie alone does nothing.
    let mut renew = form("/identity/v1/token", &[("grant_type", "refresh_token")]);
    renew.headers_mut().insert(
        header::COOKIE,
        format!("magentos_session={second}").parse().unwrap(),
    );
    let response = app.clone().oneshot(renew).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Logging out ends the session and clears the cookie.
    let mut logout = in_cookie_mode(form("/identity/v1/logout", &[]));
    logout.headers_mut().insert(
        header::COOKIE,
        format!("magentos_session={second}").parse().unwrap(),
    );
    let response = app.clone().oneshot(logout).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let (cleared, attributes) = set_cookie(&response);
    assert_eq!(cleared, "");
    assert!(attributes.contains("Max-Age=0"));
    let (status, _) = refresh(&app, &second).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
