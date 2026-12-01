use std::process::ExitCode;

use magentos_analytics::{
    AnalyticsSettings, Pipeline, bi, connect, projections, run, runtime, sources,
};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "magentos_analytics=info,tower_http=info".into()),
        )
        .init();

    let settings = match AnalyticsSettings::from_env() {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [] => {}
        [command] if command == "backfill" => return backfill(&settings).await,
        [command, name] if command == "rebuild" => return rebuild(&settings, name).await,
        [command, rest @ ..] if command == "bi" => return bi_access(&settings, rest).await,
        _ => {
            tracing::error!(
                "usage: magentos-analytics [backfill | rebuild <projection> | \
                 bi grant|revoke <role> [<project>] | bi list]"
            );
            return ExitCode::FAILURE;
        }
    }
    match run(settings, shutdown_on_signal()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the analytics service stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Reads the control plane's history up to now from `MAGENTOS_API_URL`, with
/// `MAGENTOS_TOKEN`, which must read it (`io.magentos.events.export`), then
/// exits. The token travels through the environment, never the command line.
async fn backfill(settings: &AnalyticsSettings) -> ExitCode {
    let api = std::env::var("MAGENTOS_API_URL")
        .ok()
        .and_then(|value| url::Url::parse(value.trim()).ok());
    let token = std::env::var("MAGENTOS_TOKEN")
        .ok()
        .map(|value| value.trim().to_owned());
    let (Some(api), Some(token)) = (api, token.filter(|token| !token.is_empty())) else {
        tracing::error!("backfill needs MAGENTOS_API_URL and MAGENTOS_TOKEN");
        return ExitCode::FAILURE;
    };
    let pool = match connect(&settings.database_url).await {
        Ok(pool) => pool,
        Err(error) => {
            tracing::error!("opening the analytics database failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pipeline = Pipeline::new(pool, projections());
    match sources::backfill::run(&pipeline, &api, &token).await {
        Ok(report) => {
            tracing::info!(
                read = report.read,
                position = report.position,
                "backfill done"
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!("the backfill stopped; run it again to resume: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Deletes the facts of the projection `name` and replays every recorded
/// event into it, then exits. Queries read the old facts until it is done.
async fn rebuild(settings: &AnalyticsSettings, name: &str) -> ExitCode {
    let projections = projections();
    let Some(projection) = projections
        .iter()
        .find(|projection| projection.name() == name)
    else {
        let known: Vec<&str> = projections
            .iter()
            .map(|projection| projection.name())
            .collect();
        tracing::error!(?known, "no projection is named {name}");
        return ExitCode::FAILURE;
    };
    let pool = match connect(&settings.database_url).await {
        Ok(pool) => pool,
        Err(error) => {
            tracing::error!("opening the analytics database failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime::rebuild(&pool, projection.as_ref()).await {
        Ok(replayed) => {
            tracing::info!(replayed, "rebuilt {name}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!("rebuilding {name} failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Grants, revokes, or lists BI access to the `bi` schema, then exits.
async fn bi_access(settings: &AnalyticsSettings, arguments: &[String]) -> ExitCode {
    let project = |argument: Option<&String>| match argument {
        None => Ok(None),
        Some(value) => uuid::Uuid::parse_str(value).map(Some),
    };
    let pool = match connect(&settings.database_url).await {
        Ok(pool) => pool,
        Err(error) => {
            tracing::error!("opening the analytics database failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = match arguments {
        [command] if command == "list" => {
            bi::list(&pool)
                .await
                .map_err(bi::BiError::from)
                .map(|grants| {
                    for grant in grants {
                        let project = grant
                            .project_id
                            .map_or("every project".to_owned(), |id| id.to_string());
                        println!("{}\t{project}", grant.role_name);
                    }
                })
        }
        [command, role, rest @ ..]
            if rest.len() <= 1 && (command == "grant" || command == "revoke") =>
        {
            let Ok(project) = project(rest.first()) else {
                tracing::error!("a project is a UUID");
                return ExitCode::FAILURE;
            };
            if command == "grant" {
                bi::grant(&pool, role, project, None).await
            } else {
                bi::revoke(&pool, role, project, None).await.map(|revoked| {
                    tracing::info!(revoked, "revoked BI access of {role}");
                })
            }
        }
        _ => {
            tracing::error!(
                "usage: magentos-analytics bi grant|revoke <role> [<project>] | bi list"
            );
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// A receiver that turns `true` on Ctrl+C, or SIGTERM on Unix, which
/// `docker stop` and Kubernetes send.
fn shutdown_on_signal() -> watch::Receiver<bool> {
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(async move {
        let interrupt = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        #[cfg(unix)]
        let terminate = async {
            if let Ok(mut signal) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                signal.recv().await;
            }
        };
        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();
        tokio::select! {
            () = interrupt => {}
            () = terminate => {}
        }
        let _ = stop.send(true);
    });
    stopped
}
