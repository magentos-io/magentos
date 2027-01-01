//! Signing in a device without a browser (RFC 8628), such as
//! `magentos login --device` over SSH.
//!
//! 1. The device posts to `POST /identity/v1/device/authorize` and shows its
//!    person the `user_code` and `verification_uri`.
//! 2. On any browser, the person opens `GET /identity/v1/device`, checks the
//!    code, and picks a provider: the page posts to
//!    `POST /identity/v1/device/login/{slug}`, which starts the usual sign-in
//!    (see [`crate::login`]) on behalf of the device.
//! 3. The provider's callback finds or creates the account, as for any
//!    sign-in, and approves the device authorization.
//! 4. Meanwhile the device polls `POST /identity/v1/token` with
//!    `grant_type=urn:ietf:params:oauth:grant-type:device_code` and gets an
//!    access token and a session token once, after approval.
//!
//! A device code is phishing bait: someone who sends their code to another
//! person gets that person's session if they approve it. The page asks the
//! person to check the code, approving takes a form posted from the page
//! itself (never a link from elsewhere), and the page cannot be framed.

use axum::{
    Form, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use magentos_contracts::DeviceSignInResponse;
use rand::Rng;
use serde::Deserialize;
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    agents::{hash_key, random_base62},
    db,
    login::{self, Target},
    routes::AppState,
    sessions::{self, SessionHolder, SessionPolicy},
};

const AUTHORIZE_OPERATION: &str = "device.authorize";
const DENY_OPERATION: &str = "device.deny";
const POLL_OPERATION: &str = "device.poll";
/// How long the person has to enter the code and sign in.
const DEVICE_SECONDS: i64 = 10 * 60;
/// Seconds between polls; each poll that comes sooner adds this much.
const POLL_INTERVAL_SECONDS: i32 = 5;
/// Marker of device codes.
const DEVICE_CODE_MARKER: &str = "mid_";
/// Letters of user codes: no vowels, so no word is spelled by accident, and
/// none easily mistaken for a digit.
const USER_CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";
const USER_CODE_LENGTH: usize = 8;

/// A new user code, as stored: 8 letters.
fn new_user_code() -> String {
    let mut random = rand::thread_rng();
    (0..USER_CODE_LENGTH)
        .map(|_| char::from(USER_CODE_ALPHABET[random.gen_range(0..USER_CODE_ALPHABET.len())]))
        .collect()
}

/// A user code as people type it, without separators and in upper case, or
/// `None` when it cannot be one.
fn normalize_user_code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|character| !matches!(character, '-' | ' '))
        .map(|character| character.to_ascii_uppercase())
        .collect();
    (code.len() == USER_CODE_LENGTH && code.bytes().all(|byte| USER_CODE_ALPHABET.contains(&byte)))
        .then_some(code)
}

/// A stored user code as it is shown: `BDFH-JKLM`.
fn display_user_code(code: &str) -> String {
    let (first, second) = code.split_at(USER_CODE_LENGTH / 2);
    format!("{first}-{second}")
}

/// `POST /identity/v1/device/authorize`: codes for a new device sign-in.
pub(crate) async fn authorize(State(state): State<AppState>) -> Response {
    if state.providers.list().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "invalid_request",
                "error_description": "sign-in is not configured",
            })),
        )
            .into_response();
    }
    let device_code = format!("{DEVICE_CODE_MARKER}{}", random_base62(43));
    let user_code = match record(&state.pool, &hash_key(&device_code)).await {
        Ok(user_code) => user_code,
        Err(error) => {
            tracing::error!(%error, "recording a device sign-in failed");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "error": "server_error",
                    "error_description": "the device sign-in could not start",
                })),
            )
                .into_response();
        }
    };
    let verification_uri = format!("{}/v1/device", state.issuer);
    let shown = display_user_code(&user_code);
    let response = DeviceSignInResponse {
        verification_uri_complete: format!("{verification_uri}?user_code={shown}"),
        verification_uri,
        device_code,
        user_code: shown,
        expires_in: DEVICE_SECONDS.unsigned_abs(),
        interval: POLL_INTERVAL_SECONDS.unsigned_abs().into(),
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(response)).into_response()
}

/// Records a device sign-in and returns its user code.
async fn record(pool: &PgPool, device_code_hash: &str) -> Result<String, sqlx::Error> {
    let mut transaction = db::begin_change(pool, AUTHORIZE_OPERATION, None).await?;
    sqlx::query("DELETE FROM device_authorizations WHERE expires_at < now() - interval '1 day'")
        .execute(&mut *transaction)
        .await?;
    // A user code that is taken is drawn again; with 20^8 codes this is rare.
    let user_code = loop {
        let user_code = new_user_code();
        let inserted = sqlx::query(
            "INSERT INTO device_authorizations
                (id, device_code_hash, user_code, expires_at, interval_seconds)
             VALUES ($1, $2, $3, now() + make_interval(secs => $4), $5)
             ON CONFLICT (user_code) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(device_code_hash)
        .bind(&user_code)
        .bind(DEVICE_SECONDS as f64)
        .bind(POLL_INTERVAL_SECONDS)
        .execute(&mut *transaction)
        .await?;
        if inserted.rows_affected() == 1 {
            break user_code;
        }
    };
    transaction.commit().await?;
    Ok(user_code)
}

/// The device sign-in waiting for `user_code`, if any.
async fn pending(pool: &PgPool, user_code: &str) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM device_authorizations
         WHERE user_code = $1 AND expires_at > now()
           AND approved_at IS NULL AND denied_at IS NULL",
    )
    .bind(user_code)
    .fetch_optional(pool)
    .await
}

/// A page of the device flow. It is never cached or framed, and posts only
/// to the service itself.
pub(crate) fn page(status: StatusCode, title: &str, body: &str) -> Response {
    page_posting_to(status, title, body, "'self'")
}

/// [`page`] whose forms may also end in a redirect to `form_action`, a CSP
/// source list: browsers check the destination of a redirect that follows a
/// form post.
pub(crate) fn page_posting_to(
    status: StatusCode,
    title: &str,
    body: &str,
    form_action: &str,
) -> Response {
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; form-action {form_action}; frame-ancestors 'none'"
    );
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title} · Magentos</title><style>\
         body{{font-family:system-ui,sans-serif;max-width:28rem;margin:4rem auto;padding:0 1rem;\
         line-height:1.5;color:#1f2328;background:#fff}}\
         @media (prefers-color-scheme:dark){{body{{color:#e6edf3;background:#0d1117}}}}\
         code{{font-size:1.5rem;letter-spacing:.1em}}input,button{{font:inherit;padding:.4rem .8rem}}\
         button{{display:block;margin:.5rem 0;width:100%}}.error{{color:#cf222e}}\
         </style></head><body><h1>{title}</h1>{body}</body></html>",
        title = escape(title),
    );
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::CONTENT_SECURITY_POLICY, csp.as_str()),
        ],
        Html(html),
    )
        .into_response()
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn entry_form(error: Option<&str>) -> String {
    let error = error
        .map(|error| format!("<p class=\"error\">{}</p>", escape(error)))
        .unwrap_or_default();
    format!(
        "{error}<p>Enter the code your device shows.</p>\
         <form method=\"get\" action=\"device\">\
         <input name=\"user_code\" autocomplete=\"off\" autofocus placeholder=\"BDFH-JKLM\" \
         aria-label=\"Code\"> <button type=\"submit\">Continue</button></form>"
    )
}

#[derive(Deserialize)]
pub(crate) struct PageQuery {
    user_code: Option<String>,
}

/// `GET /identity/v1/device`: where the person enters the code, checks it,
/// and picks a provider.
pub(crate) async fn device_page(
    State(state): State<AppState>,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some(typed) = query.user_code.as_deref() else {
        return page(StatusCode::OK, "Sign in a device", &entry_form(None));
    };
    let Some(user_code) = normalize_user_code(typed) else {
        return page(
            StatusCode::BAD_REQUEST,
            "Sign in a device",
            &entry_form(Some("That is not a code a device shows.")),
        );
    };
    match pending(&state.pool, &user_code).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return page(
                StatusCode::NOT_FOUND,
                "Sign in a device",
                &entry_form(Some(
                    "This code expired or was used. Start again on the device.",
                )),
            );
        }
        Err(error) => {
            tracing::error!(%error, "reading a device sign-in failed");
            return page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Sign in a device",
                "<p class=\"error\">Something failed. Try again.</p>",
            );
        }
    }
    let shown = display_user_code(&user_code);
    let buttons: String = state
        .providers
        .list()
        .iter()
        .map(|provider| {
            format!(
                "<form method=\"post\" action=\"device/login/{slug}\">\
                 <input type=\"hidden\" name=\"user_code\" value=\"{shown}\">\
                 <button type=\"submit\">Continue with {name}</button></form>",
                slug = escape(&provider.slug),
                name = escape(&provider.name),
            )
        })
        .collect();
    page(
        StatusCode::OK,
        "Sign in a device",
        &format!(
            "<p>Check that your device shows this code:</p><p><code>{shown}</code></p>\
             <p>Continue only if you started this sign-in yourself. Whoever holds the device \
             will act as you.</p>{buttons}"
        ),
    )
}

#[derive(Deserialize)]
pub(crate) struct LoginForm {
    user_code: String,
}

/// `POST /identity/v1/device/login/{slug}`: signs the person in at the
/// provider on behalf of the device. Posted by the device page only.
pub(crate) async fn login(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    // Browsers say where a request comes from; only the device page may
    // approve a device.
    let from_elsewhere = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|site| !matches!(site, "same-origin" | "none"));
    if from_elsewhere {
        return page(
            StatusCode::FORBIDDEN,
            "Sign in a device",
            &entry_form(Some("Enter the code on this page yourself.")),
        );
    }
    let Some(provider) = state.providers.by_slug(&slug) else {
        return page(
            StatusCode::NOT_FOUND,
            "Sign in a device",
            &entry_form(Some("No such identity provider.")),
        );
    };
    let device = match normalize_user_code(&form.user_code) {
        Some(user_code) => pending(&state.pool, &user_code).await,
        None => Ok(None),
    };
    match device {
        Ok(Some(device)) => login::send_to_provider(&state, provider, Target::Device(device)).await,
        Ok(None) => page(
            StatusCode::NOT_FOUND,
            "Sign in a device",
            &entry_form(Some(
                "This code expired or was used. Start again on the device.",
            )),
        ),
        Err(error) => {
            tracing::error!(%error, "reading a device sign-in failed");
            page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Sign in a device",
                "<p class=\"error\">Something failed. Try again.</p>",
            )
        }
    }
}

/// Approves `device` for `user_id`, in the sign-in's transaction. `false`
/// when it expired or was decided already.
pub(crate) async fn approve(
    transaction: &mut Transaction<'static, Postgres>,
    device: Uuid,
    user_id: Uuid,
    provider_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let approved = sqlx::query(
        "UPDATE device_authorizations
         SET approved_at = now(), user_id = $2, provider_id = $3
         WHERE id = $1 AND expires_at > now() AND approved_at IS NULL AND denied_at IS NULL",
    )
    .bind(device)
    .bind(user_id)
    .bind(provider_id)
    .execute(&mut **transaction)
    .await?;
    Ok(approved.rows_affected() == 1)
}

/// The page after the person signed in for a device.
pub(crate) fn approved() -> Response {
    page(
        StatusCode::OK,
        "Device signed in",
        "<p>You can close this page and go back to your device.</p>",
    )
}

/// Refuses `device` with `reason`, which its next poll reports, and says so.
pub(crate) async fn refused(pool: &PgPool, device: Uuid, reason: &str) -> Response {
    let denied = async {
        let mut transaction = db::begin_change(pool, DENY_OPERATION, None).await?;
        sqlx::query(
            "UPDATE device_authorizations SET denied_at = now(), denied_reason = $2
             WHERE id = $1 AND approved_at IS NULL AND denied_at IS NULL",
        )
        .bind(device)
        .bind(reason)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await
    };
    if let Err(error) = denied.await {
        tracing::error!(%error, "refusing a device sign-in failed");
    }
    page(
        StatusCode::FORBIDDEN,
        "Device not signed in",
        &format!("<p class=\"error\">{}</p>", escape(reason)),
    )
}

/// Why a poll gets no tokens (RFC 8628 section 3.5).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PollError {
    /// The person has not signed in yet.
    #[error("authorization_pending")]
    Pending,
    /// The device polls too often; it must wait longer.
    #[error("slow_down")]
    SlowDown,
    /// The codes expired.
    #[error("expired_token")]
    Expired,
    /// The sign-in was refused, for this reason.
    #[error("access_denied: {0}")]
    Denied(String),
    /// Unknown, or its tokens were handed out already.
    #[error("invalid_grant")]
    Invalid,
}

#[derive(FromRow)]
struct Authorization {
    id: Uuid,
    expires_at: DateTime<Utc>,
    interval_seconds: i32,
    last_polled_at: Option<DateTime<Utc>>,
    user_id: Option<Uuid>,
    provider_id: Option<Uuid>,
    approved_at: Option<DateTime<Utc>>,
    denied_reason: Option<String>,
    denied_at: Option<DateTime<Utc>>,
    redeemed_at: Option<DateTime<Utc>>,
}

/// A device's poll: its session once the person signed in.
pub async fn poll(
    pool: &PgPool,
    sessions_policy: SessionPolicy,
    device_code: &str,
    user_agent: Option<&str>,
) -> Result<Result<(String, SessionHolder), PollError>, sqlx::Error> {
    if !device_code.starts_with(DEVICE_CODE_MARKER) {
        return Ok(Err(PollError::Invalid));
    }
    let mut transaction = db::begin_change(pool, POLL_OPERATION, None).await?;
    let Some(authorization) = sqlx::query_as::<_, Authorization>(
        "SELECT id, expires_at, interval_seconds, last_polled_at, user_id, provider_id,
                approved_at, denied_reason, denied_at, redeemed_at
         FROM device_authorizations WHERE device_code_hash = $1 FOR UPDATE",
    )
    .bind(hash_key(device_code))
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(Err(PollError::Invalid));
    };
    let now = Utc::now();
    if authorization.redeemed_at.is_some() {
        return Ok(Err(PollError::Invalid));
    }
    if authorization.expires_at <= now {
        return Ok(Err(PollError::Expired));
    }
    if authorization.denied_at.is_some() {
        return Ok(Err(PollError::Denied(
            authorization
                .denied_reason
                .unwrap_or_else(|| "the sign-in was refused".to_owned()),
        )));
    }
    let too_soon = authorization.last_polled_at.is_some_and(|polled| {
        polled + chrono::Duration::seconds(authorization.interval_seconds.into()) > now
    });
    if too_soon {
        sqlx::query(
            "UPDATE device_authorizations
             SET interval_seconds = interval_seconds + $2, last_polled_at = now()
             WHERE id = $1",
        )
        .bind(authorization.id)
        .bind(POLL_INTERVAL_SECONDS)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        return Ok(Err(PollError::SlowDown));
    }
    sqlx::query("UPDATE device_authorizations SET last_polled_at = now() WHERE id = $1")
        .bind(authorization.id)
        .execute(&mut *transaction)
        .await?;
    let (Some(_), Some(user_id), Some(provider_id)) = (
        authorization.approved_at,
        authorization.user_id,
        authorization.provider_id,
    ) else {
        transaction.commit().await?;
        return Ok(Err(PollError::Pending));
    };

    let role: Option<String> = sqlx::query_scalar(
        "SELECT instance_role FROM accounts
         WHERE user_id = $1 AND status = 'active' AND deleted_at IS NULL",
    )
    .bind(user_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(role) = role else {
        transaction.commit().await?;
        return Ok(Err(PollError::Denied(
            "this account is disabled".to_owned(),
        )));
    };
    sqlx::query("UPDATE device_authorizations SET redeemed_at = now() WHERE id = $1")
        .bind(authorization.id)
        .execute(&mut *transaction)
        .await?;
    let (token, session_id) = sessions::create(
        &mut transaction,
        sessions_policy,
        user_id,
        provider_id,
        user_agent,
    )
    .await?;
    transaction.commit().await?;
    Ok(Ok((
        token,
        SessionHolder {
            session_id,
            user_id,
            provider_id,
            instance_role: sessions::role(&role),
            delegation: None,
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::{display_user_code, new_user_code, normalize_user_code};

    #[test]
    fn user_codes_read_as_people_type_them() {
        let code = new_user_code();
        assert_eq!(normalize_user_code(&code).as_deref(), Some(code.as_str()));
        let shown = display_user_code(&code);
        assert_eq!(shown.len(), 9);
        assert_eq!(normalize_user_code(&shown.to_lowercase()), Some(code));
        assert_eq!(
            normalize_user_code(" bdfh jklm ").as_deref(),
            Some("BDFHJKLM")
        );
        assert_eq!(normalize_user_code("BDFH-JKLA"), None);
        assert_eq!(normalize_user_code("BDFH-JKL"), None);
    }
}
