//! Whether a session's token may open a shell. The API decides: the shell
//! asks `GET /v1/me` and needs [`capability::SHELL_USE`] in the answer.

use std::time::Duration;

use magentos_client::{ApiClient, ClientError};
use magentos_contracts::{ShellErrorCode, UserId, capability};
use url::Url;

/// How long the API may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Why a token may not open a shell, with the message the browser shows.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    /// Stable code for the browser.
    pub code: ShellErrorCode,
    /// What to tell the person.
    pub message: String,
}

impl Refusal {
    fn new(code: ShellErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Asks the API who `token` belongs to, and accepts it only if it may use the
/// shell. `user` is the label an operator acts as, sent like the CLI sends it.
pub async fn authorize(api_url: &Url, token: &str, user: Option<UserId>) -> Result<(), Refusal> {
    if token.trim().is_empty() {
        return Err(Refusal::new(
            ShellErrorCode::Unauthorized,
            "No token was sent.",
        ));
    }
    let mut builder = ApiClient::builder(api_url.clone())
        .user_agent(concat!("magentos-shell/", env!("CARGO_PKG_VERSION")))
        .timeout(TIMEOUT)
        .token(token);
    if let Some(user) = user {
        builder = builder.acting_user(user.0);
    }
    let client = builder.build().map_err(|error: ClientError| {
        Refusal::new(ShellErrorCode::Unauthorized, error.to_string())
    })?;
    let me = client.me().await.map_err(|error| match error.http_status {
        None => Refusal::new(
            ShellErrorCode::ApiUnavailable,
            "The shell could not reach the Magentos API.",
        ),
        Some(403) => Refusal::new(ShellErrorCode::Forbidden, error.message),
        Some(_) => Refusal::new(ShellErrorCode::Unauthorized, error.message),
    })?;
    if me
        .capabilities
        .iter()
        .any(|name| name == capability::SHELL_USE)
    {
        Ok(())
    } else {
        Err(Refusal::new(
            ShellErrorCode::Forbidden,
            "The web shell is not offered to this token: it is for operators, and the API \
             must be built with its `shell` feature and run with MAGENTOS_SHELL_ENABLED.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ShellErrorCode, capability};
    use serde_json::json;
    use url::Url;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    use super::authorize;

    async fn api(status: u16, body: serde_json::Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/me"))
            .and(header("authorization", "Bearer secret-token"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        server
    }

    fn me(capabilities: &[&str]) -> serde_json::Value {
        json!({
            "principal": {"kind": "operator", "label": null},
            "server_version": "1.18.0",
            "capabilities": capabilities,
        })
    }

    fn url(server: &MockServer) -> Url {
        format!("{}/", server.uri()).parse().unwrap()
    }

    #[tokio::test]
    async fn accepts_a_token_the_api_grants_the_shell() {
        let server = api(200, me(&[capability::TASK_READ, capability::SHELL_USE])).await;

        assert_eq!(authorize(&url(&server), "secret-token", None).await, Ok(()));
    }

    #[tokio::test]
    async fn refuses_a_token_without_the_shell_capability() {
        let server = api(200, me(&[capability::TASK_READ])).await;

        let refusal = authorize(&url(&server), "secret-token", None)
            .await
            .unwrap_err();
        assert_eq!(refusal.code, ShellErrorCode::Forbidden);
    }

    #[tokio::test]
    async fn refuses_a_token_the_api_rejects() {
        let server = api(
            401,
            json!({"error": {"code": "UNAUTHORIZED", "message": "bad token", "retryable": false}}),
        )
        .await;

        let refusal = authorize(&url(&server), "secret-token", None)
            .await
            .unwrap_err();
        assert_eq!(refusal.code, ShellErrorCode::Unauthorized);
    }

    #[tokio::test]
    async fn refuses_a_blank_token_without_calling_the_api() {
        let refusal = authorize(&"http://127.0.0.1:9/".parse().unwrap(), "  ", None)
            .await
            .unwrap_err();
        assert_eq!(refusal.code, ShellErrorCode::Unauthorized);
    }

    #[tokio::test]
    async fn says_when_the_api_cannot_be_reached() {
        let refusal = authorize(
            &"http://127.0.0.1:9/".parse().unwrap(),
            "secret-token",
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(refusal.code, ShellErrorCode::ApiUnavailable);
    }
}
