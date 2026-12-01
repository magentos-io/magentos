use std::{env, net::SocketAddr, path::PathBuf, time::Duration};

use magentos_api::{
    GitProxySettings, IdentitySettings, parse_allowed_origins, run_git_hook, serve,
};
use magentos_domain::BaseUrlPolicy;
use magentos_providers::{OpenBaoAuth, OpenBaoSettings};
use magentos_storage::SecretCipher;
use magentos_worker::WorkerConfig;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

fn main() {
    // The Git proxy's mirrors run this binary as their hook: it needs neither
    // the database nor a runtime, and prints only for Git.
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(("git-hook", hook)) = args
        .split_first()
        .map(|(first, rest)| (first.as_str(), rest))
    {
        std::process::exit(run_git_hook(hook));
    }
    run_server();
}

#[tokio::main]
async fn run_server() {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "magentos_api=debug,magentos_worker=info,tower_http=info".into()
            }),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let database_url = env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let bind_address = env::var("MAGENTOS_BIND_ADDRESS")
        .unwrap_or_else(|_| "0.0.0.0:8080".to_owned())
        .parse::<SocketAddr>()
        .expect("MAGENTOS_BIND_ADDRESS must be a socket address");
    let secret_key = env::var("MAGENTOS_SECRET_KEY")
        .expect("MAGENTOS_SECRET_KEY must be a base64-encoded 32-byte root key");
    let secret_key_version =
        env::var("MAGENTOS_SECRET_KEY_VERSION").unwrap_or_else(|_| "v1".to_owned());
    let secret_cipher = SecretCipher::from_base64(&secret_key, secret_key_version)
        .expect("MAGENTOS_SECRET_KEY must be a base64-encoded 32-byte root key");

    let tracker_policy = BaseUrlPolicy {
        allow_private_hosts: env::var("MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS")
            .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true")),
    };
    if tracker_policy.allow_private_hosts {
        tracing::warn!(
            "MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS is set: tracker connections may target \
             http and private hosts; use it for local development only"
        );
    }

    let identity = identity_settings();

    // The outbox workers usually run as their own `magentos-worker` process;
    // this runs them inside the API instead, with the same MAGENTOS_WORKER_*
    // and event bus settings.
    let worker = env::var("MAGENTOS_EMBEDDED_WORKER")
        .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true"))
        .then(|| WorkerConfig::from_env().unwrap_or_else(|error| panic!("{error}")));

    // Origins of browser clients, such as a web console, that may call the API.
    let cors_origins =
        parse_allowed_origins(&env::var("MAGENTOS_CORS_ALLOWED_ORIGINS").unwrap_or_default())
            .unwrap_or_else(|error| panic!("MAGENTOS_CORS_ALLOWED_ORIGINS: {error}"));

    let git_proxy = git_proxy_settings();

    let secrets = secrets_settings();
    if secrets.is_some() {
        tracing::info!("scoped secrets are kept in OpenBao");
    }

    // The web shell runs as its own service; this only tells operators'
    // clients that the deployment offers it (see docs/SHELL.md).
    let shell = env::var("MAGENTOS_SHELL_ENABLED")
        .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true"));
    if shell {
        tracing::info!("the web shell is offered to operators");
    }

    serve(
        &database_url,
        bind_address,
        secret_cipher,
        tracker_policy,
        identity,
        worker,
        cors_origins,
        git_proxy,
        shell,
        secrets,
        analytics_url(),
    )
    .await
    .expect("Magentos API must run");
}

/// Where the analytics service runs (`MAGENTOS_ANALYTICS_URL`), if the
/// deployment runs one: `/analytics` is forwarded there.
fn analytics_url() -> Option<url::Url> {
    let value = env::var("MAGENTOS_ANALYTICS_URL").ok()?;
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let url = url::Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .expect(
            "MAGENTOS_ANALYTICS_URL must be the analytics service's http or https URL, \
             such as http://analytics:8086",
        );
    Some(url)
}

/// Where the identity service runs (`MAGENTOS_IDENTITY_URL`), and the `iss`
/// of its tokens (`MAGENTOS_IDENTITY_ISSUER`, by default that URL followed by
/// `/identity`). Every bearer token is checked with it.
fn identity_settings() -> IdentitySettings {
    let url = env::var("MAGENTOS_IDENTITY_URL")
        .ok()
        .and_then(|value| url::Url::parse(value.trim()).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .expect(
            "MAGENTOS_IDENTITY_URL must be the identity service's http or https URL, \
             such as http://identity:8085",
        );
    let issuer = env::var("MAGENTOS_IDENTITY_ISSUER")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{}/identity", url.as_str().trim_end_matches('/')));
    IdentitySettings { url, issuer }
}

/// The Git proxy's settings, when `MAGENTOS_GIT_MIRROR_DIR` enables it.
/// The vault of scoped secrets (`MAGENTOS_SECRETS_BACKEND=openbao`, see
/// docs/SECRETS.md); unset offers no secrets.
fn secrets_settings() -> Option<OpenBaoSettings> {
    match env::var("MAGENTOS_SECRETS_BACKEND")
        .unwrap_or_default()
        .trim()
    {
        "" => return None,
        "openbao" => {}
        other => panic!("MAGENTOS_SECRETS_BACKEND must be openbao or unset, not {other}"),
    }
    let url = env::var("MAGENTOS_OPENBAO_URL")
        .ok()
        .and_then(|value| url::Url::parse(value.trim()).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .expect(
            "MAGENTOS_OPENBAO_URL must be OpenBao's http or https URL, such as http://openbao:8200",
        );
    let mount = env::var("MAGENTOS_OPENBAO_MOUNT")
        .ok()
        .map(|value| value.trim().trim_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "magentos".to_owned());
    assert!(
        mount
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-/".contains(&byte)),
        "MAGENTOS_OPENBAO_MOUNT must be a path of letters, digits, '_', '-', and '/'"
    );
    let auth = match (
        configured("MAGENTOS_OPENBAO_ROLE_ID"),
        configured("MAGENTOS_OPENBAO_SECRET_ID"),
        configured("MAGENTOS_OPENBAO_TOKEN"),
    ) {
        (Some(role_id), Some(secret_id), _) => OpenBaoAuth::AppRole { role_id, secret_id },
        (None, None, Some(token)) => {
            tracing::warn!(
                "MAGENTOS_OPENBAO_TOKEN is set: use it for local development only, and an \
                 AppRole (MAGENTOS_OPENBAO_ROLE_ID and MAGENTOS_OPENBAO_SECRET_ID) elsewhere"
            );
            OpenBaoAuth::Token(token)
        }
        _ => panic!(
            "OpenBao needs MAGENTOS_OPENBAO_ROLE_ID and MAGENTOS_OPENBAO_SECRET_ID, or \
             MAGENTOS_OPENBAO_TOKEN for development (each also as a *_FILE)"
        ),
    };
    Some(OpenBaoSettings {
        url,
        mount,
        namespace: configured("MAGENTOS_OPENBAO_NAMESPACE"),
        auth,
    })
}

/// The value of `name`, or the content of the file `name_FILE` names, trimmed;
/// `None` when neither is set or the value is empty.
fn configured(name: &str) -> Option<String> {
    let value = match env::var_os(format!("{name}_FILE")).filter(|path| !path.is_empty()) {
        Some(path) => std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{name}_FILE: cannot read {}: {error}", path.display())),
        None => env::var(name).unwrap_or_default(),
    };
    Some(value.trim().to_owned()).filter(|value| !value.is_empty())
}

fn git_proxy_settings() -> Option<GitProxySettings> {
    let mirror_dir = env::var_os("MAGENTOS_GIT_MIRROR_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)?;
    let hook_program = env::current_exe()
        .expect("the Git proxy runs this binary as its hook, so its path must be known");
    let mut settings = GitProxySettings::new(mirror_dir, hook_program);
    if let Ok(value) = env::var("MAGENTOS_GIT_MAX_REQUEST_BYTES") {
        settings.max_request_bytes = value
            .trim()
            .parse()
            .expect("MAGENTOS_GIT_MAX_REQUEST_BYTES must be a number of bytes");
    }
    if let Ok(value) = env::var("MAGENTOS_GIT_FETCH_INTERVAL_SECONDS") {
        settings.fetch_interval = Duration::from_secs(
            value
                .trim()
                .parse()
                .expect("MAGENTOS_GIT_FETCH_INTERVAL_SECONDS must be a number of seconds"),
        );
    }
    Some(settings)
}
