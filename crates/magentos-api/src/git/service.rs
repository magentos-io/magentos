//! The smart HTTP routes: the ref advertisement, fetches, and pushes.

use std::{process::Stdio, sync::Arc};

use axum::{
    body::{Body, BodyDataStream, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use magentos_contracts::{AgentPrincipal, RepositoryId, RepositoryResponse, TaskId};
use magentos_domain::push_target;
use magentos_providers::GitHttpAuthorization;
use magentos_storage::StorageError;
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdout},
};
use uuid::Uuid;

use super::{
    Mirrors,
    auth::{GitCaller, authenticate},
    command::{authorize, git, run},
    error::GitError,
    hook::{BASE_VARIABLE, EPOCH_VARIABLE, REMOTE_VARIABLE, TASK_VARIABLE},
    mirror::Mirror,
    pktline::{Commands, FLUSH, MAX_COMMANDS_BYTES, encode, parse_commands, refusal_report},
};
use crate::{error::ApiError, state::AppState};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Service {
    UploadPack,
    ReceivePack,
}

impl Service {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "git-upload-pack" => Some(Self::UploadPack),
            "git-receive-pack" => Some(Self::ReceivePack),
            _ => None,
        }
    }

    /// The Git subcommand, such as `upload-pack`.
    fn command(self) -> &'static str {
        match self {
            Self::UploadPack => "upload-pack",
            Self::ReceivePack => "receive-pack",
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct InfoRefsQuery {
    service: Option<String>,
}

/// `GET /git/<repository>.git/info/refs?service=…`: the refs of the mirror,
/// fetched from the host if stale.
pub(crate) async fn info_refs(
    State(state): State<AppState>,
    Path(repository): Path<String>,
    Query(query): Query<InfoRefsQuery>,
    headers: HeaderMap,
) -> Result<Response, GitError> {
    let mirrors = mirrors(&state)?;
    let service = query
        .service
        .as_deref()
        .and_then(Service::parse)
        .ok_or_else(|| {
            GitError::BadRequest("only Git's smart HTTP protocol is served".to_owned())
        })?;
    let caller = authenticate(&state, &headers).await?;
    if service == Service::ReceivePack && matches!(caller, GitCaller::Operator) {
        return Err(GitError::Forbidden(
            "only an agent pushes, to the branch of a lease it holds",
        ));
    }
    let (repository, authorization) = resolve(&state, caller, &repository).await?;
    let mirror = mirrors.open(&repository, &authorization).await?;

    let mut command = git(&mirrors.settings().mirror_dir);
    command.args([service.command(), "--stateless-rpc", "--advertise-refs"]);
    let advertisement = run(command, [&mirror.path])
        .await
        .map_err(GitError::Unavailable)?;
    let mut body = encode(format!("# service=git-{}\n", service.command()).as_bytes());
    body.extend_from_slice(FLUSH);
    body.extend(advertisement);
    Ok(git_response(
        &format!("application/x-git-{}-advertisement", service.command()),
        Body::from(body),
    ))
}

/// `POST /git/<repository>.git/git-upload-pack`: a fetch, served by the mirror.
pub(crate) async fn upload_pack(
    State(state): State<AppState>,
    Path(repository): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, GitError> {
    let mirrors = mirrors(&state)?;
    let caller = authenticate(&state, &headers).await?;
    let (repository, authorization) = resolve(&state, caller, &repository).await?;
    let Mirror { path, _guard } = mirrors.open(&repository, &authorization).await?;
    // Reading needs no lock: a fetch of the mirror only adds objects.
    drop(_guard);

    let mut command = git(&mirrors.settings().mirror_dir);
    command.args(["upload-pack", "--stateless-rpc"]).arg(&path);
    let child = spawn(command)?;
    Ok(stream_through(
        child,
        Vec::new(),
        body.into_data_stream(),
        mirrors.settings().max_request_bytes,
        None,
        "application/x-git-upload-pack-result",
    ))
}

/// `POST /git/<repository>.git/git-receive-pack`: a push, accepted only for
/// the task branch of a lease the agent holds, and forwarded to the host by
/// the mirror's hook.
pub(crate) async fn receive_pack(
    State(state): State<AppState>,
    Path(repository): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, GitError> {
    let mirrors = mirrors(&state)?;
    let caller = authenticate(&state, &headers).await?;
    let GitCaller::Agent(agent) = caller else {
        return Err(GitError::Forbidden(
            "only an agent pushes, to the branch of a lease it holds",
        ));
    };
    let (repository, authorization) = resolve(&state, caller, &repository).await?;
    let max_bytes = mirrors.settings().max_request_bytes;

    let mut stream = body.into_data_stream();
    let (head, commands) = read_commands(&mut stream).await?;
    let (task_id, lease_epoch) = match push_target(&commands.updates) {
        Ok(lease) => lease,
        Err(refusal) => return refuse(&commands, &refusal.to_string(), stream, max_bytes).await,
    };
    let target = match state
        .store
        .prepare_push(repository.id, task_id, agent, lease_epoch)
        .await
    {
        Ok(target) => target,
        Err(error) => match lease_refusal(&error, task_id, lease_epoch) {
            Some(reason) => return refuse(&commands, &reason, stream, max_bytes).await,
            None => return Err(GitError::Api(error.into())),
        },
    };

    // Held until the push ends, so a fetch cannot move the branch meanwhile.
    let mirror = mirrors.open(&repository, &authorization).await?;
    let mut command = git(&mirrors.settings().mirror_dir);
    authorize(&mut command, &authorization);
    command
        .env(TASK_VARIABLE, task_id.0.to_string())
        .env(EPOCH_VARIABLE, lease_epoch.to_string())
        .env(BASE_VARIABLE, &target.base_sha)
        .env(REMOTE_VARIABLE, target.git_remote_url.as_str())
        .arg("-c")
        .arg(hooks_path_setting(mirrors))
        .args(["receive-pack", "--stateless-rpc"])
        .arg(&mirror.path);
    let child = spawn(command)?;
    tracing::info!(
        repository_id = %repository.id.0,
        task_id = %task_id.0,
        lease_epoch,
        agent_id = %agent.agent_id.0,
        "receiving a push through the Git proxy"
    );
    Ok(stream_through(
        child,
        head,
        stream,
        max_bytes,
        Some(mirror),
        "application/x-git-receive-pack-result",
    ))
}

fn mirrors(state: &AppState) -> Result<&Arc<Mirrors>, GitError> {
    state.git_mirrors.as_ref().ok_or(GitError::Disabled)
}

fn hooks_path_setting(mirrors: &Mirrors) -> String {
    format!(
        "core.hooksPath={}",
        mirrors.hooks_dir().to_string_lossy().replace('\\', "/")
    )
}

/// Loads the repository the caller may reach and the credential that reaches
/// its host. An agent only sees the repositories of its own project.
async fn resolve(
    state: &AppState,
    caller: GitCaller,
    segment: &str,
) -> Result<(RepositoryResponse, GitHttpAuthorization), GitError> {
    let id = segment
        .strip_suffix(".git")
        .unwrap_or(segment)
        .parse::<Uuid>()
        .map(RepositoryId)
        .map_err(|_| GitError::NotFound)?;
    let repository = match state.store.get_repository(id).await {
        Ok(repository) => repository,
        Err(StorageError::RepositoryNotFound) => return Err(GitError::NotFound),
        Err(error) => return Err(GitError::Api(error.into())),
    };
    if let GitCaller::Agent(AgentPrincipal { project_id, .. }) = caller
        && repository.project_id != project_id
    {
        return Err(GitError::NotFound);
    }
    let connection_id = repository.connection_id.ok_or_else(|| {
        GitError::BadRequest(
            "the repository has no connection, so Magentos cannot reach its host".to_owned(),
        )
    })?;
    let connection = state.git_host_connection(connection_id).await?;
    let authorization = connection
        .adapter
        .git_http_authorization(&connection.context)
        .map_err(ApiError::from)?;
    Ok((repository, authorization))
}

/// Reads the body until the command section of the push is complete.
async fn read_commands(stream: &mut BodyDataStream) -> Result<(Vec<u8>, Commands), GitError> {
    let mut head = Vec::new();
    loop {
        match parse_commands(&head) {
            Ok(Some(commands)) => return Ok((head, commands)),
            Ok(None) if head.len() <= MAX_COMMANDS_BYTES => {}
            Ok(None) => return Err(GitError::BadRequest("the push names too many refs".into())),
            Err(error) => return Err(GitError::BadRequest(error.to_string())),
        }
        match stream.next().await {
            Some(Ok(chunk)) => head.extend_from_slice(&chunk),
            Some(Err(error)) => {
                return Err(GitError::BadRequest(format!(
                    "cannot read the push request: {error}"
                )));
            }
            None => {
                return Err(GitError::BadRequest(
                    "the push request ended before its commands".into(),
                ));
            }
        }
    }
}

/// Why a lease check refused a push, in words for the agent, or `None` when
/// the error is not about the lease.
fn lease_refusal(error: &StorageError, task_id: TaskId, lease_epoch: i64) -> Option<String> {
    let task = task_id.0;
    Some(match error {
        StorageError::LeaseNotHeld => format!("you do not hold a lease of task {task}"),
        StorageError::StaleLeaseEpoch => {
            format!("lease {lease_epoch} of task {task} is no longer the current one")
        }
        StorageError::LeaseExpired => format!("your lease of task {task} expired"),
        StorageError::TaskNotFound => format!("task {task} is not a task of this repository"),
        StorageError::TaskNotProposable => format!("task {task} no longer accepts work"),
        _ => return None,
    })
}

/// Answers a push refused before Git ran. The rest of the body is read first,
/// so the client is not cut off while it still sends its pack.
async fn refuse(
    commands: &Commands,
    reason: &str,
    mut stream: BodyDataStream,
    max_bytes: u64,
) -> Result<Response, GitError> {
    tracing::info!(reason, "the Git proxy refused a push");
    let mut read = 0_u64;
    while let Some(Ok(chunk)) = stream.next().await {
        read += chunk.len() as u64;
        if read > max_bytes {
            return Err(GitError::TooLarge);
        }
    }
    if !commands.wants_report() {
        return Ok((StatusCode::FORBIDDEN, format!("{reason}\n")).into_response());
    }
    Ok(git_response(
        "application/x-git-receive-pack-result",
        Body::from(refusal_report(commands, reason)),
    ))
}

fn spawn(mut command: tokio::process::Command) -> Result<Child, GitError> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| GitError::Unavailable(format!("cannot run git: {error}")))
}

/// Feeds `head` and the rest of the request body to Git, at most `max_bytes`
/// in all, and streams Git's output back. `mirror` stays locked until Git
/// ends. If the client goes away, the child is dropped, which kills it.
fn stream_through(
    mut child: Child,
    head: Vec<u8>,
    mut rest: BodyDataStream,
    max_bytes: u64,
    mirror: Option<Mirror>,
    content_type: &str,
) -> Response {
    if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            let mut written = head.len() as u64;
            if stdin.write_all(&head).await.is_err() {
                return;
            }
            while let Some(chunk) = rest.next().await {
                let Ok(chunk) = chunk else { return };
                written += chunk.len() as u64;
                if written > max_bytes {
                    tracing::warn!(max_bytes, "a Git request body exceeded the limit");
                    return;
                }
                if stdin.write_all(&chunk).await.is_err() {
                    return;
                }
            }
        });
    }
    if let Some(mut stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut message = String::new();
            if stderr.read_to_string(&mut message).await.is_ok() && !message.trim().is_empty() {
                tracing::debug!(stderr = message.trim(), "git");
            }
        });
    }
    let stdout = child.stdout.take();
    let output = Output {
        stdout,
        child: Some(child),
        _mirror: mirror,
    };
    let stream = futures_util::stream::unfold(output, |mut output| async move {
        let stdout = output.stdout.as_mut()?;
        let mut buffer = vec![0_u8; 64 * 1024];
        match stdout.read(&mut buffer).await {
            Ok(0) | Err(_) => {
                output.stdout = None;
                if let Some(mut child) = output.child.take()
                    && let Ok(status) = child.wait().await
                    && !status.success()
                {
                    tracing::debug!(%status, "git ended with an error");
                }
                None
            }
            Ok(read) => {
                buffer.truncate(read);
                Some((Ok::<_, std::io::Error>(Bytes::from(buffer)), output))
            }
        }
    });
    git_response(content_type, Body::from_stream(stream))
}

struct Output {
    stdout: Option<ChildStdout>,
    child: Option<Child>,
    _mirror: Option<Mirror>,
}

fn git_response(content_type: &str, body: Body) -> Response {
    let mut response = body.into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}
