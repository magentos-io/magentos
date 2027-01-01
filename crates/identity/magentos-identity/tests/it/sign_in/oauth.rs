//! Connected clients (an MCP client, say) signing a person in through the
//! browser: registration, the usual provider sign-in, onboarding, consent,
//! and the tokens of the agent the person chose.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::Response,
};
use sqlx::PgPool;
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

use super::{
    MockProvider, OPERATOR_TOKEN, VERIFIER, call, challenge, claims, form, get_request, invite,
    query, redeem, refresh, service, sign_in_at,
};

const APP_REDIRECT: &str = "http://127.0.0.1:43999/oauth/callback";

async fn raw(app: &Router, request: Request<Body>) -> Response {
    app.clone().oneshot(request).await.unwrap()
}

async fn text(response: Response) -> String {
    String::from_utf8_lossy(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).into_owned()
}

fn location(response: &Response) -> Url {
    Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap()
}

async fn register(app: &Router, redirect: &str) -> String {
    let request = Request::post("/identity/v1/oauth/register")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "client_name": "Test <b>client</b>",
                "redirect_uris": [redirect],
                "token_endpoint_auth_method": "none",
            })
            .to_string(),
        ))
        .unwrap();
    let (status, _, body) = call(app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["token_endpoint_auth_method"], "none");
    body["client_id"].as_str().unwrap().to_owned()
}

fn authorize_path(client_id: &str, redirect: &str) -> String {
    format!(
        "/identity/v1/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri={}\
         &code_challenge={}&code_challenge_method=S256&state=client-state\
         &resource=https%3A%2F%2Fmcp.example.test%2Fmcp",
        url::form_urlencoded::byte_serialize(redirect.as_bytes()).collect::<String>(),
        challenge(),
    )
}

/// Authorizes, signs in at `slug` as `subject`, and returns where the service
/// sent the browser (the consent screen, or the client on a refusal), with
/// the cookie it set.
async fn sign_in(
    app: &Router,
    provider: &MockProvider,
    client_id: &str,
    slug: &str,
    subject: &str,
    email: &str,
) -> (Url, Option<String>) {
    let page = raw(app, get_request(&authorize_path(client_id, APP_REDIRECT))).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = text(page).await;
    assert!(html.contains("Test &lt;b&gt;client&lt;/b&gt;"), "{html}");
    let authorization = html
        .split("name=\"authorization\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();

    let to_provider = raw(
        app,
        get_request(&format!(
            "/identity/v1/oauth/login/{slug}?authorization={authorization}"
        )),
    )
    .await;
    assert_eq!(to_provider.status(), StatusCode::SEE_OTHER);
    let authorize = location(&to_provider);
    let (state, nonce) = (
        query(&authorize, "state").unwrap(),
        query(&authorize, "nonce").unwrap(),
    );
    let code = format!("provider-code-{subject}");
    provider.expect_code(&code, subject, email, true, &nonce);
    let back = raw(
        app,
        get_request(&format!(
            "/identity/v1/oidc/callback?code={code}&state={state}"
        )),
    )
    .await;
    assert_eq!(back.status(), StatusCode::SEE_OTHER);
    let cookie = back.headers().get(header::SET_COOKIE).map(|cookie| {
        cookie
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    if let Some(cookie) = &cookie {
        let attributes = back.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(cookie.starts_with("magentos_oauth="), "{attributes}");
        assert!(attributes.contains("HttpOnly"), "{attributes}");
        assert!(attributes.contains("SameSite=Lax"), "{attributes}");
        assert!(
            attributes.contains("Path=/identity/v1/oauth"),
            "{attributes}"
        );
    }
    (location(&back), cookie)
}

fn with_cookie(path: &str, cookie: &str) -> Request<Body> {
    Request::get(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn decision(authorization: &str, cookie: &str, pairs: &[(&str, &str)]) -> Request<Body> {
    let mut all = vec![("authorization", authorization)];
    all.extend_from_slice(pairs);
    let mut request = form("/identity/v1/oauth/consent", &all);
    request
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    request
}

async fn give_agent(pool: &PgPool, owner: Uuid, name: &str) -> (Uuid, Uuid) {
    let (agent, project) = (Uuid::new_v4(), Uuid::new_v4());
    sqlx::query(
        "INSERT INTO known_agents (agent_id, project_id, owner_id, name) VALUES ($1, $2, $3, $4)",
    )
    .bind(agent)
    .bind(project)
    .bind(owner)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    (agent, project)
}

async fn user_id(pool: &PgPool, email: &str) -> Uuid {
    sqlx::query_scalar("SELECT user_id FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn authorization_of(consent: &Url) -> String {
    query(consent, "authorization").unwrap()
}

async fn redeem_for(
    app: &Router,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> (StatusCode, serde_json::Value) {
    let (status, _, body) = call(
        app,
        form(
            "/identity/v1/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", client_id),
                ("code", code),
                ("code_verifier", verifier),
                ("redirect_uri", APP_REDIRECT),
            ],
        ),
    )
    .await;
    (status, body)
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_person_signs_a_client_in_as_one_of_their_agents(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;

    // A first sign-in through a provider that creates accounts.
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock-jit",
        "ada-sub",
        "ada@example.com",
    )
    .await;
    let cookie = cookie.expect("the callback sets the browser's secret");
    assert!(consent.path().ends_with("/v1/oauth/consent"), "{consent}");
    let authorization = authorization_of(&consent);
    let ada = user_id(&pool, "ada@example.com").await;

    // Without an agent of their own, they are told to register one.
    let page = raw(&app, with_cookie(consent.as_str(), &cookie)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = text(page).await;
    assert!(html.contains("Register an agent first"), "{html}");
    assert!(!html.contains("Approve"), "{html}");

    // Another person's agent is not offered.
    give_agent(&pool, Uuid::new_v4(), "someone else's").await;
    let (agent, project) = give_agent(&pool, ada, "Ada's agent").await;
    let page = raw(&app, with_cookie(consent.as_str(), &cookie)).await;
    let html = text(page).await;
    assert!(
        html.contains("Ada&#39;s agent") || html.contains("Ada's agent"),
        "{html}"
    );
    assert!(!html.contains("someone else"), "{html}");
    assert!(html.contains("Approve"), "{html}");

    let approved = raw(
        &app,
        decision(
            &authorization,
            &cookie,
            &[("decision", "approve"), ("agent_id", &agent.to_string())],
        ),
    )
    .await;
    assert_eq!(approved.status(), StatusCode::SEE_OTHER);
    let back = location(&approved);
    assert!(back.as_str().starts_with(APP_REDIRECT), "{back}");
    assert_eq!(query(&back, "state").as_deref(), Some("client-state"));
    let code = query(&back, "code").unwrap();
    assert!(code.starts_with("mic_"));

    // The client redeems it for the agent's tokens, naming the person.
    let (status, tokens) = redeem_for(&app, &client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let token = claims(tokens["access_token"].as_str().unwrap());
    assert_eq!(token["kind"], "agent");
    assert_eq!(token["sub"], format!("mrn:io.magentos:agent:{agent}"));
    assert_eq!(token["project"], project.to_string());
    assert_eq!(token["act"]["sub"], format!("mrn:io.magentos:user:{ada}"));
    // The token is limited to what the MCP server's tools call.
    assert_eq!(token["scopes"], serde_json::json!(["io.magentos.mcp"]));
    assert!(token.get("instance_role").is_none());

    // The session refreshes as the same agent.
    let session = tokens["refresh_token"].as_str().unwrap().to_owned();
    let (status, next) = refresh(&app, &session).await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(
        claims(next["access_token"].as_str().unwrap())["sub"],
        token["sub"]
    );

    // The code spends once, and a copy ends the session it opened.
    let (status, replay) = redeem_for(&app, &client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{replay}");
    assert_eq!(replay["error"], "invalid_grant");
    let (status, _) = refresh(&app, next["refresh_token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_session_ends_with_the_agent(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock-jit",
        "bo-sub",
        "bo@example.com",
    )
    .await;
    let cookie = cookie.unwrap();
    let bo = user_id(&pool, "bo@example.com").await;
    let (agent, _) = give_agent(&pool, bo, "Bo's agent").await;
    let approved = raw(
        &app,
        decision(
            &authorization_of(&consent),
            &cookie,
            &[("decision", "approve"), ("agent_id", &agent.to_string())],
        ),
    )
    .await;
    let code = query(&location(&approved), "code").unwrap();
    let (_, tokens) = redeem_for(&app, &client_id, &code, VERIFIER).await;
    let session = tokens["refresh_token"].as_str().unwrap();

    sqlx::query("UPDATE known_agents SET disabled_at = now() WHERE agent_id = $1")
        .bind(agent)
        .execute(&pool)
        .await
        .unwrap();

    let (status, body) = refresh(&app, session).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "invalid_grant");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn only_the_browser_that_signed_in_decides_and_only_for_its_own_agents(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock-jit",
        "cy-sub",
        "cy@example.com",
    )
    .await;
    let cookie = cookie.unwrap();
    let authorization = authorization_of(&consent);
    let cy = user_id(&pool, "cy@example.com").await;
    let (mine, _) = give_agent(&pool, cy, "mine").await;
    let (theirs, _) = give_agent(&pool, Uuid::new_v4(), "theirs").await;

    // Another browser, with the link but not the secret, sees and decides nothing.
    let stranger = raw(&app, get_request(consent.as_str())).await;
    assert_eq!(stranger.status(), StatusCode::NOT_FOUND);
    let forged = raw(
        &app,
        decision(
            &authorization,
            "magentos_oauth=not-the-secret",
            &[("decision", "approve"), ("agent_id", &mine.to_string())],
        ),
    )
    .await;
    assert_eq!(forged.status(), StatusCode::NOT_FOUND);

    // A form posted from another site is refused.
    let mut cross_site = decision(
        &authorization,
        &cookie,
        &[("decision", "approve"), ("agent_id", &mine.to_string())],
    );
    cross_site
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    assert_eq!(raw(&app, cross_site).await.status(), StatusCode::FORBIDDEN);

    // An agent that is not theirs is not approved, and nothing is decided.
    let other = raw(
        &app,
        decision(
            &authorization,
            &cookie,
            &[("decision", "approve"), ("agent_id", &theirs.to_string())],
        ),
    )
    .await;
    assert_eq!(other.status(), StatusCode::BAD_REQUEST);
    let decided: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM oauth_authorizations WHERE decided_at IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(decided, 0);

    // Refusing sends the client an error and no code.
    let denied = raw(
        &app,
        decision(&authorization, &cookie, &[("decision", "deny")]),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::SEE_OTHER);
    let back = location(&denied);
    assert_eq!(query(&back, "error").as_deref(), Some("access_denied"));
    assert_eq!(query(&back, "code"), None);
    assert_eq!(query(&back, "state").as_deref(), Some("client-state"));
    // It was decided once.
    let again = raw(
        &app,
        decision(
            &authorization,
            &cookie,
            &[("decision", "approve"), ("agent_id", &mine.to_string())],
        ),
    )
    .await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_usual_sign_in_rules_apply_and_a_refusal_reaches_the_client(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;

    // `mock` only lets invited people in: nobody invited this one.
    let (back, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock",
        "dee-sub",
        "dee@example.com",
    )
    .await;

    assert!(cookie.is_none());
    assert!(back.as_str().starts_with(APP_REDIRECT), "{back}");
    assert_eq!(query(&back, "error").as_deref(), Some("access_denied"));
    assert_eq!(query(&back, "code"), None);

    // Invited, the same person goes through to consent.
    invite(&pool, "dee@example.com").await;
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock",
        "dee-sub",
        "dee@example.com",
    )
    .await;
    assert!(cookie.is_some());
    assert!(consent.path().ends_with("/v1/oauth/consent"), "{consent}");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_code_is_bound_to_its_client_its_redirect_and_its_verifier(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;
    let other_client = register(&app, APP_REDIRECT).await;
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock-jit",
        "ed-sub",
        "ed@example.com",
    )
    .await;
    let cookie = cookie.unwrap();
    let ed = user_id(&pool, "ed@example.com").await;
    let (agent, _) = give_agent(&pool, ed, "Ed's").await;
    let approve = |code_of: Url| async move { query(&code_of, "code").unwrap() };
    let approved = raw(
        &app,
        decision(
            &authorization_of(&consent),
            &cookie,
            &[("decision", "approve"), ("agent_id", &agent.to_string())],
        ),
    )
    .await;
    let code = approve(location(&approved)).await;

    // Another client cannot redeem it, and the failed try spends it.
    let (status, body) = redeem_for(&app, &other_client, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = redeem_for(&app, &client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A wrong verifier spends a fresh code too.
    let (consent, cookie) = sign_in(
        &app,
        &provider,
        &client_id,
        "mock-jit",
        "ed-sub",
        "ed@example.com",
    )
    .await;
    let approved = raw(
        &app,
        decision(
            &authorization_of(&consent),
            &cookie.unwrap(),
            &[("decision", "approve"), ("agent_id", &agent.to_string())],
        ),
    )
    .await;
    let code = query(&location(&approved), "code").unwrap();
    let (status, _) = redeem_for(
        &app,
        &client_id,
        &code,
        "a-wrong-verifier-that-is-long-enough-for-pkce-yes",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = redeem_for(&app, &client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_request_that_cannot_be_trusted_redirects_nowhere(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;

    // An unknown client, and a redirect the client did not register.
    for path in [
        authorize_path("mcl_doesnotexistdoesnotexistdoesnot", APP_REDIRECT),
        authorize_path(&client_id, "http://127.0.0.1:43999/elsewhere"),
        authorize_path(&client_id, "https://attacker.example/callback"),
    ] {
        let response = raw(&app, get_request(&path)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert!(response.headers().get(header::LOCATION).is_none(), "{path}");
    }

    // Tokens are issued only for the MCP endpoints the deployment runs.
    let elsewhere =
        authorize_path(&client_id, APP_REDIRECT).replace("mcp.example.test", "attacker.example");
    let response = raw(&app, get_request(&elsewhere)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        query(&location(&response), "error").as_deref(),
        Some("invalid_target")
    );

    // A registered client that asks for something unsupported hears about it.
    let plain = authorize_path(&client_id, APP_REDIRECT).replace("S256", "plain");
    let response = raw(&app, get_request(&plain)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        query(&location(&response), "error").as_deref(),
        Some("invalid_request")
    );
    let implicit = authorize_path(&client_id, APP_REDIRECT)
        .replace("response_type=code", "response_type=token");
    let response = raw(&app, get_request(&implicit)).await;
    assert_eq!(
        query(&location(&response), "error").as_deref(),
        Some("unsupported_response_type")
    );
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn registration_takes_public_clients_with_safe_redirects_only(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let post = |body: serde_json::Value| {
        Request::post("/identity/v1/oauth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };

    for redirect in [
        "http://attacker.example/callback",
        "javascript:alert(1)",
        "https://client.example/callback#fragment",
    ] {
        let (status, _, body) =
            call(&app, post(serde_json::json!({"redirect_uris": [redirect]}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{redirect}");
        assert_eq!(body["error"], "invalid_redirect_uri", "{redirect}");
    }
    let (status, _, body) = call(&app, post(serde_json::json!({"redirect_uris": []}))).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_redirect_uri"))
    );
    let (status, _, body) = call(
        &app,
        post(serde_json::json!({
            "redirect_uris": ["https://client.example/callback"],
            "token_endpoint_auth_method": "client_secret_basic",
        })),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_client_metadata"))
    );

    // Registrations are bounded.
    for _ in 0..120 {
        register(&app, "https://client.example/callback").await;
    }
    let (status, _, body) = call(
        &app,
        post(serde_json::json!({"redirect_uris": ["https://client.example/callback"]})),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_server_describes_itself_to_clients(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;

    for path in [
        "/identity/.well-known/oauth-authorization-server",
        "/identity/.well-known/openid-configuration",
    ] {
        let (status, _, metadata) = call(&app, get_request(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(metadata["issuer"], "http://127.0.0.1:8080/identity");
        assert_eq!(
            metadata["authorization_endpoint"],
            "http://127.0.0.1:8080/identity/v1/oauth/authorize"
        );
        assert_eq!(
            metadata["token_endpoint"],
            "http://127.0.0.1:8080/identity/v1/token"
        );
        assert_eq!(
            metadata["registration_endpoint"],
            "http://127.0.0.1:8080/identity/v1/oauth/register"
        );
        assert_eq!(
            metadata["code_challenge_methods_supported"],
            serde_json::json!(["S256"])
        );
        assert_eq!(
            metadata["token_endpoint_auth_methods_supported"],
            serde_json::json!(["none"])
        );
    }
}

fn authed(method: &str, path: &str, token: &str, key: Option<&str>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
    request.body(Body::empty()).unwrap()
}

/// Connects a client for `email`, as one agent they own, and signs them in
/// to the console. Returns the client's session token, the console's access
/// token, and the agent.
async fn connect(
    app: &Router,
    provider: &MockProvider,
    pool: &PgPool,
    client_id: &str,
    subject: &str,
    email: &str,
) -> (String, String, Uuid) {
    let (consent, cookie) = sign_in(app, provider, client_id, "mock-jit", subject, email).await;
    let user = user_id(pool, email).await;
    let (agent, _) = give_agent(pool, user, &format!("{subject}'s agent")).await;
    let approved = raw(
        app,
        decision(
            &authorization_of(&consent),
            &cookie.unwrap(),
            &[("decision", "approve"), ("agent_id", &agent.to_string())],
        ),
    )
    .await;
    let code = query(&location(&approved), "code").unwrap();
    let (status, tokens) = redeem_for(app, client_id, &code, VERIFIER).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    let back = sign_in_at(app, provider, "mock-jit", subject, email, true).await;
    let (status, console) = redeem(app, &query(&back, "code").unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{console}");
    (
        tokens["refresh_token"].as_str().unwrap().to_owned(),
        console["access_token"].as_str().unwrap().to_owned(),
        agent,
    )
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_person_lists_and_ends_the_sessions_of_their_clients(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;
    let (session, console, agent) = connect(
        &app,
        &provider,
        &pool,
        &client_id,
        "ada-sub",
        "ada@example.com",
    )
    .await;
    let (_, other_console, _) = connect(
        &app,
        &provider,
        &pool,
        &client_id,
        "bo-sub",
        "bo@example.com",
    )
    .await;

    // The person sees their own sessions, and only those.
    let (status, _, listed) = call(
        &app,
        authed("GET", "/identity/v1/oauth/sessions", &console, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let sessions = listed["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1, "{listed}");
    assert_eq!(sessions[0]["client_id"], client_id);
    assert_eq!(sessions[0]["client_name"], "Test <b>client</b>");
    assert_eq!(sessions[0]["agent_id"], agent.to_string());
    assert_eq!(sessions[0]["agent_name"], "ada-sub's agent");
    assert!(sessions[0].get("revoked_at").is_none(), "{listed}");
    let id = sessions[0]["id"].as_str().unwrap().to_owned();

    // Without signing in, there is nothing to list: the operator token is
    // refused once people sign in through providers.
    let (status, _, _) = call(
        &app,
        authed("GET", "/identity/v1/oauth/sessions", OPERATOR_TOKEN, None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Nobody ends another person's session, and it says nothing of it.
    let path = format!("/identity/v1/oauth/sessions/{id}");
    let (status, _, body) = call(
        &app,
        authed("DELETE", &path, &other_console, Some("other-1")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _, _) = call(&app, authed("DELETE", &path, &console, None)).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an Idempotency-Key is required"
    );

    // The owner ends it; a retry under the same key says the same.
    let (status, _, ended) = call(&app, authed("DELETE", &path, &console, Some("end-1"))).await;
    assert_eq!(status, StatusCode::OK, "{ended}");
    assert!(ended["revoked_at"].is_string(), "{ended}");
    let (status, _, again) = call(&app, authed("DELETE", &path, &console, Some("end-1"))).await;
    assert_eq!((status, &again), (StatusCode::OK, &ended));
    let (status, _, later) = call(&app, authed("DELETE", &path, &console, Some("end-2"))).await;
    assert_eq!(status, StatusCode::OK, "{later}");
    assert_eq!(
        later["revoked_at"], ended["revoked_at"],
        "ending it again changes nothing"
    );

    // It is gone from the list, and the client can no longer refresh.
    let (_, _, listed) = call(
        &app,
        authed("GET", "/identity/v1/oauth/sessions", &console, None),
    )
    .await;
    assert!(
        listed["sessions"].as_array().unwrap().is_empty(),
        "{listed}"
    );
    let (status, body) = refresh(&app, &session).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // The other person's session is untouched.
    let (_, _, theirs) = call(
        &app,
        authed("GET", "/identity/v1/oauth/sessions", &other_console, None),
    )
    .await;
    assert_eq!(theirs["sessions"].as_array().unwrap().len(), 1, "{theirs}");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn a_client_in_use_is_not_forgotten_as_unused(pool: PgPool) {
    let provider = MockProvider::start().await;
    let app = service(&pool, &provider, &[]).await;
    let client_id = register(&app, APP_REDIRECT).await;
    let (session, _, _) = connect(
        &app,
        &provider,
        &pool,
        &client_id,
        "cy-sub",
        "cy@example.com",
    )
    .await;

    // Unused for nearly a month, the client refreshes its session.
    sqlx::query("UPDATE oauth_clients SET expires_at = now() + interval '1 day'")
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = refresh(&app, &session).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let days: f64 = sqlx::query_scalar(
        "SELECT (extract(epoch FROM expires_at - now()) / 86400)::float8 FROM oauth_clients",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(days > 29.0, "the client's life was renewed: {days}");
}
