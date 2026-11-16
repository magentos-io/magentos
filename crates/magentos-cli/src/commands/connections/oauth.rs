//! `magentos connections oauth` implementation.

use std::{net::SocketAddr, process::Command, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{Query, State},
    response::Html,
    routing::get,
};
use clap::{Args as ClapArgs, ValueEnum};
use magentos_contracts::{
    CompleteOAuthConnectionRequest, ConnectionOwner, ConnectionProvider, OAuthClient,
    OrganizationId, ProjectId, StartOAuthConnectionRequest, StartOAuthConnectionResponse, UserId,
};
use serde::Deserialize;
use tokio::{
    net::TcpListener,
    sync::{Mutex, oneshot},
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, ensure_success},
    error::CliError,
};

const DEFAULT_CALLBACK_PORT: u16 = 50209;
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
type CallbackSender = oneshot::Sender<Result<Callback, CliError>>;

/// Arguments for authorizing an OAuth connection.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable connection name.
    #[arg(long)]
    name: String,
    /// Principal type that owns the connection.
    #[arg(long, value_enum)]
    owner_type: OwnerType,
    /// UUID of the user, organization, or project that owns the connection.
    #[arg(long)]
    owner_id: Uuid,
    /// Provider kind registered by the API, such as `github`.
    #[arg(long)]
    provider: String,
    /// Provider-specific non-secret JSON configuration.
    #[arg(long, default_value = "{}")]
    provider_config: String,
}

/// Supported connection owner kinds.
#[derive(Clone, Copy, ValueEnum)]
enum OwnerType {
    /// A user owns the connection.
    User,
    /// An organization owns the connection.
    Organization,
    /// A project owns the connection.
    Project,
}

/// Starts a local callback listener, opens the provider URL, and completes OAuth.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let callback_address = SocketAddr::from(([127, 0, 0, 1], DEFAULT_CALLBACK_PORT));
    let listener = TcpListener::bind(callback_address).await?;
    let (callback_sender, callback_receiver) = oneshot::channel();
    let (shutdown_sender, shutdown_receiver) = oneshot::channel();
    let callback_state = CallbackState {
        sender: Arc::new(Mutex::new(Some(callback_sender))),
    };
    let callback_server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/callback", get(callback))
                .with_state(callback_state),
        )
        .with_graceful_shutdown(async {
            let _ = shutdown_receiver.await;
        })
        .await
    });

    let owner = match args.owner_type {
        OwnerType::User => ConnectionOwner::User(UserId(args.owner_id)),
        OwnerType::Organization => ConnectionOwner::Organization(OrganizationId(args.owner_id)),
        OwnerType::Project => ConnectionOwner::Project(ProjectId(args.owner_id)),
    };
    let provider = ConnectionProvider::new(args.provider)?;
    let provider_config = serde_json::from_str(&args.provider_config)?;
    let response = ensure_success(
        client
            .http()
            .post(client.versioned_endpoint("connections/oauth/authorize")?)
            .json(&StartOAuthConnectionRequest {
                owner,
                provider,
                name: args.name,
                provider_config,
                client: OAuthClient::Cli,
            })
            .send()
            .await?,
    )
    .await?
    .json::<StartOAuthConnectionResponse>()
    .await?;

    println!(
        "Open this URL to authorize the connection:\n{}",
        response.authorization_url
    );
    if let Err(error) = open_browser(response.authorization_url.as_str()) {
        eprintln!("Could not open the browser automatically: {error}");
    }

    let callback = tokio::time::timeout(CALLBACK_TIMEOUT, callback_receiver)
        .await
        .map_err(|_| CliError::OAuth("timed out waiting for the local callback".to_owned()))?
        .map_err(|_| CliError::OAuth("local callback listener stopped unexpectedly".to_owned()))?;
    let _ = shutdown_sender.send(());
    callback_server
        .await
        .map_err(|error| CliError::OAuth(error.to_string()))?
        .map_err(CliError::Io)?;
    let callback = callback?;

    let response = client
        .http()
        .post(client.versioned_endpoint("connections/oauth/complete")?)
        .json(&CompleteOAuthConnectionRequest {
            state: callback.state,
            code: callback.code,
        })
        .send()
        .await?;
    client.print_response(response).await
}

#[derive(Clone)]
struct CallbackState {
    sender: Arc<Mutex<Option<CallbackSender>>>,
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

struct Callback {
    code: String,
    state: String,
}

async fn callback(
    State(state): State<CallbackState>,
    Query(query): Query<CallbackQuery>,
) -> Html<&'static str> {
    let result = match (query.error, query.code, query.state) {
        (Some(error), _, _) => Err(CliError::OAuth(query.error_description.unwrap_or(error))),
        (None, Some(code), Some(state)) => Ok(Callback { code, state }),
        _ => Err(CliError::OAuth(
            "provider callback was missing code or state".to_owned(),
        )),
    };
    if let Some(sender) = state.sender.lock().await.take() {
        let _ = sender.send(result);
    }
    Html("<h1>Magentos authorization received</h1><p>You can close this window.</p>")
}

pub(crate) fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start"]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");

    command.arg(url).spawn().map(|_| ())
}
