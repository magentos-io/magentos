//! `magentos init`: an organisation, a project, a GitHub connection, and a
//! repository for this working copy, in one command that can run again.
//!
//! Each resource is looked up by name first and created only when missing,
//! under a key derived from its name, so two runs racing create it once. The
//! command only composes existing routes and needs the operator token.

use std::{future::Future, path::PathBuf, time::Duration};

use clap::Args as ClapArgs;
use magentos_client::ApiError;
use magentos_contracts::{
    ConnectionId, ConnectionOwner, ConnectionProvider, ConnectionResponse,
    CreateOrganizationRequest, CreateProjectRequest, CreateRepositoryRequest, DevicePollStatus,
    ListConnectionsResponse, ListProjectsResponse, ListRepositoriesResponse, OrganizationId,
    OrganizationResponse, PollDeviceAuthorizationRequest, ProjectOwner, ProjectResponse,
    RepositoryResponse, SetRepositoryConnectionRequest, StartDeviceAuthorizationRequest,
    validate_name,
};
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use super::connections::open_browser;
use crate::{
    client::{ApiClient, ensure_success, idempotency_key},
    error::CliError,
    workspace::{ProjectFile, derived_key},
};

/// Most resources of one kind read when looking one up by name: the API's cap.
const LOOKUP_LIMIT: u32 = 200;
/// Provider kind of the connection `init` sets up.
const GITHUB: &str = "github";

/// Arguments for binding a working copy to Magentos.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// GitHub repository, as `owner/name`.
    #[arg(long, value_parser = parse_github)]
    github: GitHubRepository,
    /// Organisation name; defaults to the repository owner.
    #[arg(long, conflicts_with = "organization_id")]
    org: Option<String>,
    /// Use this organisation instead of finding or creating one by name.
    #[arg(long)]
    organization_id: Option<Uuid>,
    /// Project name; defaults to the repository name.
    #[arg(long)]
    project: Option<String>,
    /// Use this connection instead of finding or authorizing one.
    #[arg(long)]
    connection_id: Option<Uuid>,
    /// Working copy to write `.magentos/project.json` into.
    #[arg(long, default_value = ".")]
    dir: PathBuf,
}

/// A GitHub repository named `owner/name`.
#[derive(Clone, Debug, PartialEq)]
struct GitHubRepository {
    owner: String,
    name: String,
}

impl GitHubRepository {
    fn remote_url(&self) -> Url {
        format!("https://github.com/{}/{}.git", self.owner, self.name)
            .parse()
            .expect("an owner and name of URL-safe characters make a valid URL")
    }

    /// Whether `url` is this repository's remote, with or without `.git`.
    fn is_remote(&self, url: &Url) -> bool {
        let path = url.path().trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        url.host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("github.com"))
            && path.eq_ignore_ascii_case(&format!("{}/{}", self.owner, self.name))
    }
}

fn parse_github(text: &str) -> Result<GitHubRepository, String> {
    let valid = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    match text.trim().split_once('/') {
        Some((owner, name)) if valid(owner) && valid(name) => Ok(GitHubRepository {
            owner: owner.to_owned(),
            name: name.strip_suffix(".git").unwrap_or(name).to_owned(),
        }),
        _ => Err(format!(
            "{text:?} is not a GitHub repository such as acme/app"
        )),
    }
}

/// Finds or creates each resource, then records them in the project file.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let organization_name = args.org.unwrap_or_else(|| args.github.owner.clone());
    let project_name = args.project.unwrap_or_else(|| args.github.name.clone());
    validate_name(&organization_name)?;
    validate_name(&project_name)?;

    let organization = match args.organization_id {
        Some(id) => {
            let path = format!("organizations/{id}");
            let response = client
                .http()
                .get(client.versioned_endpoint(&path)?)
                .send()
                .await?;
            ensure_success(response).await?.json().await?
        }
        None => organization(client, &organization_name).await?,
    };
    say("organization", &organization.name, organization.id.0);
    let project = project(client, organization.id, &project_name).await?;
    say("project", &project.name, project.id.0);
    let existing = find_repository(client, &project, &args.github).await?;
    let connection_id = match (
        existing
            .as_ref()
            .and_then(|repository| repository.connection_id),
        args.connection_id,
    ) {
        (_, Some(id)) => ConnectionId(id),
        (Some(id), None) => id,
        (None, None) => connection(client, organization.id).await?.id,
    };
    let repository = match existing {
        Some(repository) if repository.connection_id == Some(connection_id) => repository,
        Some(repository) => set_connection(client, repository, connection_id).await?,
        None => create_repository(client, &project, &args.github, connection_id).await?,
    };
    say("repository", &repository.name, repository.id.0);

    let file = ProjectFile {
        api_url: client.api().base_url().clone(),
        organization_id: organization.id,
        project_id: project.id,
        repository_id: repository.id,
        connection_id,
    };
    let path = file.write(&args.dir)?;
    println!(
        "Wrote {}; it holds no secret and can be committed.",
        path.display()
    );
    println!("Next: magentos agents enroll <name> --harness <harness> --model <model>");
    Ok(())
}

/// Reads one page of a listing, narrowed by `query` on the server.
async fn listing<T: DeserializeOwned>(
    client: &ApiClient,
    path: &str,
    query: &[(&str, String)],
) -> Result<T, CliError> {
    let mut url = client.versioned_endpoint(path)?;
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(name, value)| (*name, value.as_str())))
        .append_pair("limit", &LOOKUP_LIMIT.to_string());
    let response = client.http().get(url).send().await?;
    Ok(ensure_success(response).await?.json().await?)
}

/// The item that `matches`, if the page holds it. A full page without it is
/// an error: the item may lie beyond it, and creating it would duplicate it.
fn find_in<T>(
    items: Vec<T>,
    matches: impl Fn(&T) -> bool,
    what: &str,
    instead: &str,
) -> Result<Option<T>, CliError> {
    let full = items.len() >= LOOKUP_LIMIT as usize;
    match items.into_iter().find(matches) {
        Some(item) => Ok(Some(item)),
        None if full => Err(CliError::Context(format!(
            "there are more than {LOOKUP_LIMIT} {what}, so init cannot tell whether this one              exists; {instead}"
        ))),
        None => Ok(None),
    }
}

fn say(kind: &str, name: &str, id: Uuid) {
    println!("{kind:<13}{name} ({id})");
}

/// Creates under the derived `key`, then makes sure the answer names a
/// resource that still exists: within a day a key replays its first answer,
/// even for a resource deleted since. If it is gone, creates again under a
/// fresh key.
async fn create_once<T, Create, Created, Find, Found>(
    key: String,
    create: Create,
    find: Find,
) -> Result<T, CliError>
where
    Create: Fn(String) -> Created,
    Created: Future<Output = Result<T, ApiError>>,
    Find: Fn() -> Found,
    Found: Future<Output = Result<bool, CliError>>,
{
    let created = create(key).await?;
    if find().await? {
        return Ok(created);
    }
    Ok(create(idempotency_key(None, "init")).await?)
}

async fn organization(client: &ApiClient, name: &str) -> Result<OrganizationResponse, CliError> {
    let api = client.api();
    let find = || async {
        find_in(
            api.list_organizations(LOOKUP_LIMIT).await?.organizations,
            |organization| organization.name == name,
            "organizations",
            "pass --organization-id",
        )
    };
    if let Some(found) = find().await? {
        return Ok(found);
    }
    let request = CreateOrganizationRequest {
        name: name.to_owned(),
    };
    create_once(
        derived_key("init-organization", &[name]),
        |key| {
            let request = &request;
            async move { api.create_organization(request, &key).await }
        },
        || async { Ok(find().await?.is_some()) },
    )
    .await
}

async fn project(
    client: &ApiClient,
    organization_id: OrganizationId,
    name: &str,
) -> Result<ProjectResponse, CliError> {
    let api = client.api();
    let owner = ProjectOwner::Organization(organization_id);
    let find = || async {
        let page: ListProjectsResponse = listing(
            client,
            "projects",
            &[("organization_id", organization_id.0.to_string())],
        )
        .await?;
        find_in(
            page.projects,
            |project| project.name == name && project.owner.as_ref() == Some(&owner),
            "projects in this organization",
            "pass another --org or --organization-id",
        )
    };
    if let Some(found) = find().await? {
        return Ok(found);
    }
    let request = CreateProjectRequest {
        name: name.to_owned(),
        owner: owner.clone(),
    };
    create_once(
        derived_key("init-project", &[&organization_id.0.to_string(), name]),
        |key| {
            let request = &request;
            async move { api.create_project(request, &key).await }
        },
        || async { Ok(find().await?.is_some()) },
    )
    .await
}

async fn find_repository(
    client: &ApiClient,
    project: &ProjectResponse,
    github: &GitHubRepository,
) -> Result<Option<RepositoryResponse>, CliError> {
    let page: ListRepositoriesResponse = listing(
        client,
        "repositories",
        &[("project_id", project.id.0.to_string())],
    )
    .await?;
    find_in(
        page.repositories,
        |repository| {
            repository.project_id == project.id && github.is_remote(&repository.git_remote_url)
        },
        "repositories in this project",
        "pass another --project",
    )
}

async fn create_repository(
    client: &ApiClient,
    project: &ProjectResponse,
    github: &GitHubRepository,
    connection_id: ConnectionId,
) -> Result<RepositoryResponse, CliError> {
    let api = client.api();
    let request = CreateRepositoryRequest {
        project_id: project.id,
        name: github.name.clone(),
        git_remote_url: github.remote_url(),
        default_ref: None,
        connection_id: Some(connection_id),
    };
    create_once(
        derived_key(
            "init-repository",
            &[&project.id.0.to_string(), &github.owner, &github.name],
        ),
        |key| {
            let request = &request;
            async move { api.create_repository(request, &key).await }
        },
        || async { Ok(find_repository(client, project, github).await?.is_some()) },
    )
    .await
}

async fn set_connection(
    client: &ApiClient,
    repository: RepositoryResponse,
    connection_id: ConnectionId,
) -> Result<RepositoryResponse, CliError> {
    let path = format!("repositories/{}/connection", repository.id.0);
    let response = client
        .http()
        .put(client.versioned_endpoint(&path)?)
        .header(
            "Idempotency-Key",
            derived_key(
                "init-repository-connection",
                &[&repository.id.0.to_string(), &connection_id.0.to_string()],
            ),
        )
        .json(&SetRepositoryConnectionRequest {
            connection_id: Some(connection_id),
        })
        .send()
        .await?;
    Ok(ensure_success(response).await?.json().await?)
}

/// An active GitHub connection of the organisation, or a new one the operator
/// authorizes with the device flow.
async fn connection(
    client: &ApiClient,
    organization_id: OrganizationId,
) -> Result<ConnectionResponse, CliError> {
    let api = client.api();
    let owner = ConnectionOwner::Organization(organization_id);
    let page: ListConnectionsResponse = listing(
        client,
        "connections",
        &[
            ("organization_id", organization_id.0.to_string()),
            ("provider", GITHUB.to_owned()),
            ("status", "active".to_owned()),
        ],
    )
    .await?;
    // Any of them will do, so a full page needs no warning.
    if let Some(found) = page.connections.into_iter().find(|connection| {
        connection.owner == owner
            && connection.provider.as_str() == GITHUB
            && connection.status == "active"
    }) {
        say("connection", &found.name, found.id.0);
        return Ok(found);
    }

    let device = api
        .start_device_authorization(&StartDeviceAuthorizationRequest {
            owner,
            provider: ConnectionProvider::new(GITHUB)?,
            name: GITHUB.to_owned(),
            provider_config: serde_json::json!({}),
        })
        .await?;
    println!(
        "To connect GitHub, open {} and enter the code {}",
        device.verification_uri, device.user_code
    );
    if let Err(error) = open_browser(device.verification_uri.as_str()) {
        eprintln!("Could not open the browser automatically: {error}");
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(device.expires_in.into());
    let mut interval = device.interval;
    loop {
        tokio::time::sleep(Duration::from_secs(interval.max(1).into())).await;
        if tokio::time::Instant::now() >= deadline {
            return Err(CliError::OAuth(
                "the code expired before GitHub was authorized; run init again".to_owned(),
            ));
        }
        let poll = api
            .poll_device_authorization(&PollDeviceAuthorizationRequest { id: device.id })
            .await?;
        interval = poll.interval;
        if poll.status == DevicePollStatus::Completed {
            let connection = poll.connection.ok_or_else(|| {
                CliError::OAuth("the authorization completed without a connection".to_owned())
            })?;
            say("connection", &connection.name, connection.id.0);
            return Ok(connection);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_is_named_owner_slash_name() {
        let repository = parse_github("acme/app.git").unwrap();
        assert_eq!(repository.owner, "acme");
        assert_eq!(repository.name, "app");
        for invalid in ["acme", "/app", "acme/", "acme/a b", "acme/..", "a/b/c"] {
            assert!(parse_github(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn a_remote_matches_with_or_without_git_and_in_any_case() {
        let repository = parse_github("Acme/App").unwrap();
        for url in [
            "https://github.com/acme/app.git",
            "https://github.com/Acme/App",
            "https://GitHub.com/acme/app/",
        ] {
            assert!(repository.is_remote(&url.parse().unwrap()), "{url}");
        }
        for url in [
            "https://github.com/acme/app2.git",
            "https://gitlab.com/acme/app.git",
        ] {
            assert!(!repository.is_remote(&url.parse().unwrap()), "{url}");
        }
        assert_eq!(
            repository.remote_url().as_str(),
            "https://github.com/Acme/App.git"
        );
    }

    #[test]
    fn a_full_page_without_the_item_is_refused_rather_than_duplicated() {
        let full: Vec<u32> = (0..LOOKUP_LIMIT).collect();

        assert_eq!(
            find_in(full.clone(), |n| *n == 7, "items", "x").unwrap(),
            Some(7)
        );
        assert!(matches!(
            find_in(full, |n| *n == LOOKUP_LIMIT, "items", "pass --id"),
            Err(CliError::Context(message)) if message.contains("pass --id")
        ));
        assert_eq!(
            find_in(vec![1, 2], |n| *n == 3, "items", "x").unwrap(),
            None
        );
    }
}
