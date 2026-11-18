//! GitHub's branch, pull request, and check operations.
//!
//! A branch is addressed by its short name, split into path segments so a name
//! such as `magentos/task-1` reaches `git/ref/heads/magentos/task-1`. Every
//! branch name and commit is validated before a request is built.

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use magentos_contracts::{
    CodeEntryKind, CodeOmitted, ValidationError, validate_branch_name, validate_code_path,
    validate_git_sha,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use url::Url;

use super::{
    DEFAULT_API_ROOT, GithubAdapter, array, endpoint, malformed, parse_repository, string_field,
};
use crate::{
    BaseRelation, BranchInspection, ChangedFile, CheckConclusion, CheckRun, CheckStatus,
    ComparedCommit, Comparison, Directory, DirectoryEntry, FileContent, GitHostAdapter,
    GitHttpAuthorization, MergeMethod, MergeOutcome, NewPullRequest, ProviderError, PullRequest,
    PullRequestState, TrackerContext,
};

const CHECK_RUNS_PER_PAGE: u32 = 100;
/// Check runs beyond this many pages are refused rather than silently dropped,
/// because a missing run could hide a failing check.
const MAX_CHECK_RUN_PAGES: u32 = 5;
const MAX_TITLE_CHARS: usize = 256;
/// Files GitHub lists in one comparison; it leaves out the rest.
const MAX_COMPARED_FILES: usize = 300;
/// Entries GitHub lists for one directory; it leaves out the rest.
const MAX_DIRECTORY_ENTRIES: usize = 1000;

#[async_trait]
impl GitHostAdapter for GithubAdapter {
    fn kind(&self) -> &str {
        "github"
    }

    fn git_http_authorization(
        &self,
        context: &TrackerContext,
    ) -> Result<GitHttpAuthorization, ProviderError> {
        // GitHub's Git endpoint takes a token as the password of Basic
        // authentication; the user name is ignored.
        let secret = context.require_secret()?;
        if secret.chars().any(char::is_control) {
            return Err(ProviderError::InvalidRequest(
                "the connection's stored credential is not a usable token;                  reconnect it with a valid one"
                    .into(),
            ));
        }
        let pair = STANDARD.encode(format!("x-access-token:{secret}"));
        Ok(GitHttpAuthorization::new(format!("Basic {pair}")))
    }

    fn repository_target(&self, remote: &Url) -> Result<String, ProviderError> {
        let invalid = || {
            ProviderError::InvalidRequest(
                "the repository remote must end in owner/repository".into(),
            )
        };
        let segments: Vec<&str> = remote
            .path_segments()
            .ok_or_else(invalid)?
            .filter(|segment| !segment.is_empty())
            .collect();
        let [.., owner, repository] = segments.as_slice() else {
            return Err(invalid());
        };
        let repository = repository.strip_suffix(".git").unwrap_or(repository);
        let target = format!("{owner}/{repository}");
        // The same check that guards every request path.
        parse_repository(&target).map_err(|_| invalid())?;
        Ok(target)
    }

    async fn branch_head(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
    ) -> Result<String, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_branch_name(branch).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;

        let mut segments = vec!["repos", owner, repository, "git", "ref", "heads"];
        segments.extend(branch.split('/'));
        let reference = self
            .http
            .send(self.request(context, endpoint(&root, &segments)?)?)
            .await?
            .json()?;
        Ok(reference
            .get("object")
            .and_then(|object| object.get("sha"))
            .and_then(Value::as_str)
            .filter(|sha| validate_git_sha(sha).is_ok())
            .ok_or_else(|| malformed("object.sha"))?
            .to_ascii_lowercase())
    }

    async fn inspect_branch(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
        base_sha: &str,
    ) -> Result<BranchInspection, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_git_sha(base_sha).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let head_sha = self.branch_head(context, target, branch).await?;

        // Compare against the commit just read, not the branch name, so a push
        // between the two calls cannot make the relation describe another commit.
        let basehead = format!("{base_sha}...{head_sha}");
        let mut url = endpoint(&root, &["repos", owner, repository, "compare", &basehead])?;
        // Only the relation is needed. `per_page=1` trims the commit list, but
        // GitHub still returns up to 300 changed files: about 1 MB measured over
        // 525 commits of a large repository. That is inside the transport's
        // 5 MiB cap, and a response beyond it fails loudly instead of being cut.
        url.query_pairs_mut().append_pair("per_page", "1");
        let comparison = self.http.send(self.request(context, url)?).await?.json()?;

        let relation = match string_field(&comparison, "status")? {
            "identical" => BaseRelation::Identical,
            "ahead" => BaseRelation::HeadAhead,
            "behind" => BaseRelation::HeadBehind,
            "diverged" => BaseRelation::Diverged,
            other => {
                return Err(ProviderError::Upstream(format!(
                    "unknown comparison status {other}"
                )));
            }
        };
        Ok(BranchInspection {
            head_sha,
            relation,
            ahead_by: comparison
                .get("ahead_by")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            behind_by: comparison
                .get("behind_by")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }

    async fn create_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        request: &NewPullRequest,
    ) -> Result<PullRequest, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_branch_name(&request.branch).map_err(invalid)?;
        validate_branch_name(&request.base_branch).map_err(invalid)?;
        if request.title.trim().is_empty() || request.title.chars().count() > MAX_TITLE_CHARS {
            return Err(ProviderError::InvalidRequest(format!(
                "the pull request title must be 1 to {MAX_TITLE_CHARS} characters"
            )));
        }
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let url = endpoint(&root, &["repos", owner, repository, "pulls"])?;

        let response = self
            .http
            .send(self.authorize(context, self.http.post(url))?.json(&json!({
                "title": request.title,
                "head": request.branch,
                "base": request.base_branch,
                "body": request.body,
                "draft": false,
            })))
            .await?;
        pull_request_from_json(&response.json()?)
    }

    async fn find_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
    ) -> Result<Option<PullRequest>, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_branch_name(branch).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let mut url = endpoint(&root, &["repos", owner, repository, "pulls"])?;
        url.query_pairs_mut()
            .append_pair("head", &format!("{owner}:{branch}"))
            .append_pair("state", "all")
            .append_pair("sort", "created")
            .append_pair("direction", "desc")
            .append_pair("per_page", "1");

        let response = self.http.send(self.request(context, url)?).await?;
        array(&response.json()?)?
            .first()
            .map(pull_request_from_json)
            .transpose()
    }

    async fn get_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        number: u64,
    ) -> Result<PullRequest, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        let number = pull_request_number(number)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let url = endpoint(&root, &["repos", owner, repository, "pulls", &number])?;

        let response = self.http.send(self.request(context, url)?).await?;
        pull_request_from_json(&response.json()?)
    }

    async fn list_check_runs(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
    ) -> Result<Vec<CheckRun>, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_git_sha(commit_sha).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;

        let mut runs = Vec::new();
        for page in 1..=MAX_CHECK_RUN_PAGES {
            let mut url = endpoint(
                &root,
                &[
                    "repos",
                    owner,
                    repository,
                    "commits",
                    commit_sha,
                    "check-runs",
                ],
            )?;
            url.query_pairs_mut()
                .append_pair("per_page", &CHECK_RUNS_PER_PAGE.to_string())
                .append_pair("page", &page.to_string());

            let response = self.http.send(self.request(context, url)?).await?;
            let body = response.json()?;
            let listed = body
                .get("check_runs")
                .and_then(Value::as_array)
                .ok_or_else(|| malformed("check_runs"))?;
            for run in listed {
                runs.push(check_run_from_json(run)?);
            }
            if !response.has_next_link() {
                return Ok(runs);
            }
        }
        Err(ProviderError::Upstream(format!(
            "the commit has more than {} check runs",
            CHECK_RUNS_PER_PAGE * MAX_CHECK_RUN_PAGES
        )))
    }

    async fn compare(
        &self,
        context: &TrackerContext,
        target: &str,
        base_sha: &str,
        head_sha: &str,
    ) -> Result<Comparison, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_git_sha(base_sha).map_err(invalid)?;
        validate_git_sha(head_sha).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let basehead = format!("{base_sha}...{head_sha}");
        let url = endpoint(&root, &["repos", owner, repository, "compare", &basehead])?;
        let body = self.http.send(self.request(context, url)?).await?.json()?;
        comparison_from_json(&body)
    }

    async fn read_directory(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
        path: &str,
    ) -> Result<Directory, ProviderError> {
        let body = self
            .read_contents(context, target, commit_sha, path)
            .await?;
        let Value::Array(listed) = &body else {
            return Err(ProviderError::InvalidRequest(
                "the path is a file, not a directory".into(),
            ));
        };
        let mut entries = listed
            .iter()
            .map(directory_entry_from_json)
            .collect::<Result<Vec<_>, ProviderError>>()?;
        entries.sort_by_key(|entry| {
            (
                entry.kind != CodeEntryKind::Directory,
                entry.name.to_lowercase(),
                entry.name.clone(),
            )
        });
        Ok(Directory {
            truncated: entries.len() >= MAX_DIRECTORY_ENTRIES,
            entries,
        })
    }

    async fn read_file(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
        path: &str,
        max_bytes: u64,
    ) -> Result<FileContent, ProviderError> {
        if path.is_empty() {
            return Err(ProviderError::InvalidRequest(
                "the path is a directory, not a file".into(),
            ));
        }
        let body = self
            .read_contents(context, target, commit_sha, path)
            .await?;
        if body.is_array() {
            return Err(ProviderError::InvalidRequest(
                "the path is a directory, not a file".into(),
            ));
        }
        match string_field(&body, "type")? {
            "file" => {}
            "dir" => {
                return Err(ProviderError::InvalidRequest(
                    "the path is a directory, not a file".into(),
                ));
            }
            other => {
                return Err(ProviderError::InvalidRequest(format!(
                    "the path is a {other}, not a file"
                )));
            }
        }
        let sha = string_field(&body, "sha")?.to_owned();
        let size = body
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| malformed("size"))?;
        let omit = |omitted| FileContent {
            sha: sha.clone(),
            size,
            content: None,
            omitted: Some(omitted),
        };
        // Beyond one megabyte GitHub sends no content at all.
        if size > max_bytes {
            return Ok(omit(CodeOmitted::TooLarge));
        }
        if body.get("encoding").and_then(Value::as_str) != Some("base64") {
            return Err(malformed("base64 content"));
        }
        let encoded: String = string_field(&body, "content")?
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| ProviderError::Upstream("the file content is not valid base64".into()))?;
        if bytes.len() as u64 > max_bytes {
            return Ok(omit(CodeOmitted::TooLarge));
        }
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Ok(FileContent {
                sha,
                size,
                content: Some(text),
                omitted: None,
            }),
            _ => Ok(omit(CodeOmitted::Binary)),
        }
    }

    async fn merge_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        number: u64,
        expected_head_sha: &str,
        method: MergeMethod,
    ) -> Result<MergeOutcome, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        let number = pull_request_number(number)?;
        validate_git_sha(expected_head_sha).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let url = endpoint(
            &root,
            &["repos", owner, repository, "pulls", &number, "merge"],
        )?;

        // 405 and 409 are the host declining, not the call failing.
        let response = self
            .http
            .send_accepting(
                self.authorize(context, self.http.put(url))?.json(&json!({
                    "sha": expected_head_sha,
                    "merge_method": method.as_str(),
                })),
                &[StatusCode::METHOD_NOT_ALLOWED, StatusCode::CONFLICT],
            )
            .await?;

        match response.status() {
            StatusCode::CONFLICT => Ok(MergeOutcome::HeadMoved),
            StatusCode::METHOD_NOT_ALLOWED => Ok(MergeOutcome::NotMergeable {
                reason: response
                    .message()
                    .unwrap_or_else(|| "the pull request cannot be merged".to_owned()),
            }),
            _ => {
                let body = response.json()?;
                if body.get("merged").and_then(Value::as_bool) != Some(true) {
                    return Err(ProviderError::Upstream(
                        "the host did not confirm the merge".into(),
                    ));
                }
                Ok(MergeOutcome::Merged {
                    merge_sha: string_field(&body, "sha")?.to_owned(),
                })
            }
        }
    }
}

fn invalid(error: ValidationError) -> ProviderError {
    ProviderError::InvalidRequest(error.to_string())
}

/// Renders a pull request number as a path segment, rejecting zero.
fn pull_request_number(number: u64) -> Result<String, ProviderError> {
    if number == 0 {
        return Err(ProviderError::InvalidRequest(
            "the pull request number must be positive".into(),
        ));
    }
    Ok(number.to_string())
}

fn pull_request_from_json(value: &Value) -> Result<PullRequest, ProviderError> {
    let number = value
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| malformed("number"))?;
    let merged = value.get("merged").and_then(Value::as_bool) == Some(true)
        || value.get("merged_at").is_some_and(|at| !at.is_null());
    let state = match (string_field(value, "state")?, merged) {
        (_, true) => PullRequestState::Merged,
        ("open", false) => PullRequestState::Open,
        ("closed", false) => PullRequestState::Closed,
        (other, false) => {
            return Err(ProviderError::Upstream(format!(
                "unknown pull request state {other}"
            )));
        }
    };
    let head = value.get("head").ok_or_else(|| malformed("head"))?;
    let base = value.get("base").ok_or_else(|| malformed("base"))?;
    Ok(PullRequest {
        number,
        url: string_field(value, "html_url")?.to_owned(),
        state,
        head_sha: string_field(head, "sha")?.to_ascii_lowercase(),
        head_branch: string_field(head, "ref")?.to_owned(),
        base_branch: string_field(base, "ref")?.to_owned(),
        mergeable: value.get("mergeable").and_then(Value::as_bool),
        // GitHub fills it for open pull requests too, with a trial merge.
        merge_commit_sha: value
            .get("merge_commit_sha")
            .and_then(Value::as_str)
            .filter(|_| state == PullRequestState::Merged)
            .map(str::to_ascii_lowercase),
    })
}

fn comparison_from_json(value: &Value) -> Result<Comparison, ProviderError> {
    let commits = value
        .get("commits")
        .ok_or_else(|| malformed("commits"))
        .and_then(array)?
        .iter()
        .map(|commit| {
            let message = commit
                .get("commit")
                .and_then(|commit| string_field(commit, "message").ok())
                .unwrap_or_default();
            Ok(ComparedCommit {
                sha: string_field(commit, "sha")?.to_ascii_lowercase(),
                summary: message.lines().next().unwrap_or_default().to_owned(),
                author: commit
                    .get("commit")
                    .and_then(|commit| commit.get("author"))
                    .and_then(|author| author.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    let files = match value.get("files") {
        Some(files) => array(files)?
            .iter()
            .map(|file| {
                Ok(ChangedFile {
                    path: string_field(file, "filename")?.to_owned(),
                    status: string_field(file, "status")?.to_owned(),
                    additions: file.get("additions").and_then(Value::as_u64).unwrap_or(0),
                    deletions: file.get("deletions").and_then(Value::as_u64).unwrap_or(0),
                    patch: file.get("patch").and_then(Value::as_str).map(str::to_owned),
                })
            })
            .collect::<Result<Vec<_>, ProviderError>>()?,
        None => Vec::new(),
    };
    Ok(Comparison {
        truncated: files.len() >= MAX_COMPARED_FILES,
        commits,
        files,
    })
}

impl GithubAdapter {
    /// Calls the contents API for `path` at `commit_sha`. The answer is a list
    /// for a directory and an object for anything else.
    async fn read_contents(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
        path: &str,
    ) -> Result<Value, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        validate_git_sha(commit_sha).map_err(invalid)?;
        validate_code_path(path).map_err(invalid)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;

        let mut segments = vec!["repos", owner, repository, "contents"];
        if !path.is_empty() {
            segments.extend(path.split('/'));
        }
        let mut url = endpoint(&root, &segments)?;
        url.query_pairs_mut().append_pair("ref", commit_sha);
        self.http.send(self.request(context, url)?).await?.json()
    }
}

fn directory_entry_from_json(value: &Value) -> Result<DirectoryEntry, ProviderError> {
    let kind = match string_field(value, "type")? {
        "file" => CodeEntryKind::File,
        "dir" => CodeEntryKind::Directory,
        "symlink" => CodeEntryKind::Symlink,
        "submodule" => CodeEntryKind::Submodule,
        other => {
            return Err(ProviderError::Upstream(format!(
                "unknown directory entry type {other}"
            )));
        }
    };
    Ok(DirectoryEntry {
        name: string_field(value, "name")?.to_owned(),
        path: string_field(value, "path")?.to_owned(),
        kind,
        size: match kind {
            CodeEntryKind::File | CodeEntryKind::Symlink => {
                value.get("size").and_then(Value::as_u64)
            }
            CodeEntryKind::Directory | CodeEntryKind::Submodule => None,
        },
        sha: string_field(value, "sha")?.to_owned(),
    })
}

fn check_run_from_json(value: &Value) -> Result<CheckRun, ProviderError> {
    let status = match string_field(value, "status")? {
        "completed" => CheckStatus::Completed,
        "in_progress" => CheckStatus::InProgress,
        // `queued`, `waiting`, `requested`, and `pending` all mean "not started".
        _ => CheckStatus::Queued,
    };
    let conclusion = value
        .get("conclusion")
        .and_then(Value::as_str)
        .map(|conclusion| match conclusion {
            "success" => CheckConclusion::Success,
            "failure" => CheckConclusion::Failure,
            "neutral" => CheckConclusion::Neutral,
            "cancelled" => CheckConclusion::Cancelled,
            "skipped" => CheckConclusion::Skipped,
            "timed_out" => CheckConclusion::TimedOut,
            "action_required" => CheckConclusion::ActionRequired,
            "stale" => CheckConclusion::Stale,
            _ => CheckConclusion::Unknown,
        });
    Ok(CheckRun {
        name: string_field(value, "name")?.to_owned(),
        head_sha: string_field(value, "head_sha")?.to_ascii_lowercase(),
        app_slug: value
            .get("app")
            .and_then(|app| app.get("slug"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        status,
        conclusion,
        completed_at: value
            .get("completed_at")
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|time| time.with_timezone(&Utc)),
    })
}

#[cfg(test)]
mod tests {
    use magentos_contracts::ConnectionAuthMethod;
    use magentos_domain::BaseUrlPolicy;
    use serde_json::{Value, json};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param},
    };

    use super::GithubAdapter;
    use crate::{
        BaseRelation, CheckConclusion, CheckStatus, GitHostAdapter, MergeMethod, MergeOutcome,
        NewPullRequest, ProviderError, PullRequestState, TrackerContext, TrackerHttp,
    };

    const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn adapter() -> GithubAdapter {
        GithubAdapter::new(TrackerHttp::new(BaseUrlPolicy {
            allow_private_hosts: true,
        }))
    }

    fn context(server: &MockServer) -> TrackerContext {
        TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": server.uri()}),
            Some("tok".to_owned()),
        )
    }

    fn pull_json(number: u64, state: &str) -> Value {
        json!({
            "number": number,
            "state": state,
            "html_url": format!("https://github.com/acme/app/pull/{number}"),
            "head": {"sha": HEAD, "ref": "magentos/task-1"},
            "base": {"ref": "main"},
        })
    }

    async fn mount_branch(server: &MockServer, branch_path: &str, comparison: Value) {
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/git/ref/heads/{branch_path}")))
            .and(header("authorization", "Bearer tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ref": format!("refs/heads/{branch_path}"),
                "object": {"sha": HEAD.to_ascii_uppercase(), "type": "commit"},
            })))
            .expect(1)
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/compare/{BASE}...{HEAD}")))
            .and(query_param("per_page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(comparison))
            .expect(1)
            .mount(server)
            .await;
    }

    #[test]
    fn the_repository_target_comes_from_the_end_of_the_remote() {
        for (remote, expected) in [
            ("https://github.com/acme/app.git", "acme/app"),
            ("https://github.com/acme/app", "acme/app"),
            ("https://github.com/acme/app/", "acme/app"),
            ("ssh://git@github.com/acme/app.git", "acme/app"),
            ("https://ghe.example.com/git/acme/app.git", "acme/app"),
            ("https://github.com/acme/my.repo.git", "acme/my.repo"),
        ] {
            let target = adapter().repository_target(&remote.parse().unwrap());

            assert_eq!(target.as_deref().ok(), Some(expected), "{remote}");
        }
    }

    #[test]
    fn a_remote_without_an_owner_and_repository_is_refused() {
        for remote in [
            "https://github.com",
            "https://github.com/acme",
            "https://github.com/acme/%2e%2e",
            "https://github.com/acme/..",
            "https://github.com/acme/a%20b.git",
            "mailto:someone@example.com",
        ] {
            let result = adapter().repository_target(&remote.parse().unwrap());

            assert!(
                matches!(result, Err(ProviderError::InvalidRequest(_))),
                "{remote}: {result:?}"
            );
        }
    }

    #[tokio::test]
    async fn inspecting_a_branch_compares_the_commit_it_just_read() {
        let server = MockServer::start().await;
        mount_branch(
            &server,
            "magentos/task-1",
            json!({"status": "ahead", "ahead_by": 3, "behind_by": 0}),
        )
        .await;

        let inspection = adapter()
            .inspect_branch(&context(&server), "acme/app", "magentos/task-1", BASE)
            .await
            .unwrap();

        assert_eq!(inspection.head_sha, HEAD, "the head is lower-cased");
        assert_eq!(inspection.relation, BaseRelation::HeadAhead);
        assert_eq!(inspection.ahead_by, 3);
        assert_eq!(inspection.behind_by, 0);
        assert_eq!(inspection.verify_result(HEAD), Ok(()));
    }

    #[tokio::test]
    async fn a_branch_head_is_the_commit_its_ref_points_to() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/git/ref/heads/release/2026"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ref": "refs/heads/release/2026",
                "object": {"sha": HEAD.to_ascii_uppercase(), "type": "commit"},
            })))
            .expect(1)
            .mount(&server)
            .await;

        let head = adapter()
            .branch_head(&context(&server), "acme/app", "release/2026")
            .await
            .unwrap();

        assert_eq!(head, HEAD);
    }

    #[tokio::test]
    async fn every_comparison_status_maps_to_a_relation() {
        for (status, relation) in [
            ("identical", BaseRelation::Identical),
            ("ahead", BaseRelation::HeadAhead),
            ("behind", BaseRelation::HeadBehind),
            ("diverged", BaseRelation::Diverged),
        ] {
            let server = MockServer::start().await;
            mount_branch(&server, "main", json!({"status": status})).await;

            let inspection = adapter()
                .inspect_branch(&context(&server), "acme/app", "main", BASE)
                .await
                .unwrap();

            assert_eq!(inspection.relation, relation, "{status}");
        }
    }

    #[tokio::test]
    async fn an_unknown_comparison_status_is_an_upstream_error() {
        let server = MockServer::start().await;
        mount_branch(&server, "main", json!({"status": "sideways"})).await;

        let error = adapter()
            .inspect_branch(&context(&server), "acme/app", "main", BASE)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::Upstream(_)), "{error:?}");
    }

    #[tokio::test]
    async fn a_missing_branch_is_not_found_and_is_never_compared() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/git/ref/heads/gone"))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;

        let error = adapter()
            .inspect_branch(&context(&server), "acme/app", "gone", BASE)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::NotFound), "{error:?}");
    }

    #[tokio::test]
    async fn unsafe_inputs_are_refused_without_a_request() {
        let server = MockServer::start().await;
        let adapter = adapter();
        let context = context(&server);

        for (target, branch, sha) in [
            ("acme/app", "--upload-pack=x", BASE),
            ("acme/app", "refs/heads/main", BASE),
            ("acme/app", "a..b", BASE),
            ("acme/app", "main", "not-a-sha"),
            ("acme", "main", BASE),
            ("acme/../app", "main", BASE),
        ] {
            let error = adapter
                .inspect_branch(&context, target, branch, sha)
                .await
                .unwrap_err();
            assert!(
                matches!(error, ProviderError::InvalidRequest(_)),
                "{target} {branch} {sha}: {error:?}"
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_stored_token_that_cannot_be_a_header_says_to_reconnect_and_sends_nothing() {
        let server = MockServer::start().await;
        // What a piped PowerShell secret looked like when it was stored.
        let tainted = TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": server.uri()}),
            Some("ghp_realtoken\r\n".to_owned()),
        );

        let error = adapter()
            .get_pull_request(&tainted, "acme/app", 1)
            .await
            .unwrap_err();

        let ProviderError::InvalidRequest(message) = error else {
            panic!("expected a clear refusal, not a network error: {error:?}");
        };
        assert!(message.contains("reconnect"), "{message}");
        assert!(
            !message.contains("ghp_realtoken"),
            "the secret must not leak"
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn git_authenticates_with_the_token_as_a_basic_password() {
        let server_less = TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({}),
            Some("ghp_secret".to_owned()),
        );

        let authorization = adapter().git_http_authorization(&server_less).unwrap();

        // base64("x-access-token:ghp_secret")
        assert_eq!(
            authorization.expose(),
            "Basic eC1hY2Nlc3MtdG9rZW46Z2hwX3NlY3JldA=="
        );
        assert!(!format!("{authorization:?}").contains("eC1h"));
    }

    #[test]
    fn git_needs_a_usable_credential() {
        let with = |secret: Option<&str>| {
            TrackerContext::new(
                ConnectionAuthMethod::PersonalAccessToken,
                json!({}),
                secret.map(str::to_owned),
            )
        };

        for context in [
            with(None),
            with(Some(
                "ghp_x
",
            )),
        ] {
            assert!(matches!(
                adapter().git_http_authorization(&context),
                Err(ProviderError::InvalidRequest(_))
            ));
        }
    }

    #[tokio::test]
    async fn a_connection_without_a_credential_makes_no_request() {
        let server = MockServer::start().await;
        let anonymous = TrackerContext::new(
            ConnectionAuthMethod::Public,
            json!({"base_url": server.uri()}),
            None,
        );

        let error = adapter()
            .inspect_branch(&anonymous, "acme/app", "main", BASE)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::InvalidRequest(_)));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn creating_a_pull_request_sends_the_branch_pair_and_parses_the_result() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/app/pulls"))
            .and(header("authorization", "Bearer tok"))
            .and(body_json(json!({
                "title": "Fix login",
                "head": "magentos/task-1",
                "base": "main",
                "body": "Proposed by magentos",
                "draft": false,
            })))
            .respond_with(ResponseTemplate::new(201).set_body_json(pull_json(7, "open")))
            .expect(1)
            .mount(&server)
            .await;

        let pull = adapter()
            .create_pull_request(
                &context(&server),
                "acme/app",
                &NewPullRequest {
                    branch: "magentos/task-1".to_owned(),
                    base_branch: "main".to_owned(),
                    title: "Fix login".to_owned(),
                    body: "Proposed by magentos".to_owned(),
                },
            )
            .await
            .unwrap();

        assert_eq!(pull.number, 7);
        assert_eq!(pull.state, PullRequestState::Open);
        assert_eq!(pull.head_sha, HEAD);
        assert_eq!(pull.head_branch, "magentos/task-1");
        assert_eq!(pull.base_branch, "main");
        assert_eq!(pull.url, "https://github.com/acme/app/pull/7");
        assert_eq!(pull.mergeable, None);
    }

    #[tokio::test]
    async fn a_pull_request_the_host_refuses_carries_its_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/app/pulls"))
            .respond_with(ResponseTemplate::new(422).set_body_json(
                json!({"message": "A pull request already exists for acme:magentos/task-1."}),
            ))
            .mount(&server)
            .await;

        let error = adapter()
            .create_pull_request(
                &context(&server),
                "acme/app",
                &NewPullRequest {
                    branch: "magentos/task-1".to_owned(),
                    base_branch: "main".to_owned(),
                    title: "t".to_owned(),
                    body: String::new(),
                },
            )
            .await
            .unwrap_err();

        let ProviderError::InvalidRequest(message) = error else {
            panic!("expected a rejection, got {error:?}");
        };
        assert!(message.contains("already exists"), "{message}");
    }

    #[tokio::test]
    async fn pull_requests_with_bad_titles_or_branches_are_refused_without_a_request() {
        let server = MockServer::start().await;
        let request = |branch: &str, base: &str, title: &str| NewPullRequest {
            branch: branch.to_owned(),
            base_branch: base.to_owned(),
            title: title.to_owned(),
            body: String::new(),
        };

        for bad in [
            request("magentos/task-1", "main", "  "),
            request("magentos/task-1", "main", &"t".repeat(257)),
            request("-bad", "main", "title"),
            request("magentos/task-1", "refs/heads/main", "title"),
        ] {
            let error = adapter()
                .create_pull_request(&context(&server), "acme/app", &bad)
                .await
                .unwrap_err();
            assert!(matches!(error, ProviderError::InvalidRequest(_)), "{bad:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn finding_a_pull_request_asks_for_the_newest_one_in_any_state() {
        let server = MockServer::start().await;
        let mut merged = pull_json(4, "closed");
        merged["merged_at"] = json!("2026-11-02T10:00:00Z");
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/pulls"))
            .and(query_param("head", "acme:magentos/task-1"))
            .and(query_param("state", "all"))
            .and(query_param("sort", "created"))
            .and(query_param("direction", "desc"))
            .and(query_param("per_page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([merged])))
            .expect(1)
            .mount(&server)
            .await;

        let pull = adapter()
            .find_pull_request(&context(&server), "acme/app", "magentos/task-1")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(pull.number, 4);
        assert_eq!(
            pull.state,
            PullRequestState::Merged,
            "a closed pull request with merged_at is merged"
        );
    }

    #[tokio::test]
    async fn finding_a_pull_request_returns_none_when_there_is_none() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;

        let pull = adapter()
            .find_pull_request(&context(&server), "acme/app", "magentos/task-1")
            .await
            .unwrap();

        assert_eq!(pull, None);
    }

    #[tokio::test]
    async fn reading_a_pull_request_reports_state_and_mergeability() {
        let server = MockServer::start().await;
        let mut ready = pull_json(9, "open");
        ready["mergeable"] = json!(true);
        let mut closed = pull_json(10, "closed");
        closed["mergeable"] = Value::Null;
        for (number, body) in [(9, ready), (10, closed)] {
            Mock::given(method("GET"))
                .and(path(format!("/repos/acme/app/pulls/{number}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }

        let open = adapter()
            .get_pull_request(&context(&server), "acme/app", 9)
            .await
            .unwrap();
        let closed = adapter()
            .get_pull_request(&context(&server), "acme/app", 10)
            .await
            .unwrap();

        assert_eq!(open.state, PullRequestState::Open);
        assert_eq!(open.mergeable, Some(true));
        assert_eq!(closed.state, PullRequestState::Closed);
        assert_eq!(closed.mergeable, None, "null means still being computed");
    }

    #[tokio::test]
    async fn only_a_merged_pull_request_reports_its_merge_commit() {
        let server = MockServer::start().await;
        let mut open = pull_json(11, "open");
        open["merge_commit_sha"] = json!("D".repeat(40));
        let mut merged = pull_json(12, "closed");
        merged["merged"] = json!(true);
        merged["merge_commit_sha"] = json!("D".repeat(40));
        for (number, body) in [(11, open), (12, merged)] {
            Mock::given(method("GET"))
                .and(path(format!("/repos/acme/app/pulls/{number}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }

        let open = adapter()
            .get_pull_request(&context(&server), "acme/app", 11)
            .await
            .unwrap();
        let merged = adapter()
            .get_pull_request(&context(&server), "acme/app", 12)
            .await
            .unwrap();

        assert_eq!(open.merge_commit_sha, None, "an open one has a trial merge");
        assert_eq!(merged.merge_commit_sha, Some("d".repeat(40)));
    }

    #[tokio::test]
    async fn a_comparison_lists_commits_and_files_with_their_patches() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/compare/{BASE}...{HEAD}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "ahead",
                "commits": [{
                    "sha": HEAD.to_ascii_uppercase(),
                    "commit": {
                        "message": "Fix the parser\n\nIt dropped the last token.",
                        "author": {"name": "agent"},
                    },
                }],
                "files": [
                    {"filename": "src/parse.rs", "status": "modified", "additions": 3,
                     "deletions": 1, "patch": "@@ -1 +1,3 @@"},
                    {"filename": "logo.png", "status": "added", "additions": 0, "deletions": 0},
                ],
            })))
            .expect(1)
            .mount(&server)
            .await;

        let comparison = adapter()
            .compare(&context(&server), "acme/app", BASE, HEAD)
            .await
            .unwrap();

        assert_eq!(comparison.commits.len(), 1);
        assert_eq!(comparison.commits[0].sha, HEAD);
        assert_eq!(comparison.commits[0].summary, "Fix the parser");
        assert_eq!(comparison.commits[0].author.as_deref(), Some("agent"));
        assert_eq!(comparison.files.len(), 2);
        assert_eq!(comparison.files[0].path, "src/parse.rs");
        assert_eq!(comparison.files[0].additions, 3);
        assert_eq!(comparison.files[0].patch.as_deref(), Some("@@ -1 +1,3 @@"));
        assert_eq!(
            comparison.files[1].patch, None,
            "binary files have no patch"
        );
        assert!(!comparison.truncated);
    }

    #[tokio::test]
    async fn comparing_unsafe_commits_is_refused_without_a_request() {
        let server = MockServer::start().await;

        let result = adapter()
            .compare(&context(&server), "acme/app", "main", HEAD)
            .await;

        assert!(matches!(result, Err(ProviderError::InvalidRequest(_))));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn pull_request_number_zero_is_refused_without_a_request() {
        let server = MockServer::start().await;

        let read = adapter()
            .get_pull_request(&context(&server), "acme/app", 0)
            .await;
        let merge = adapter()
            .merge_pull_request(&context(&server), "acme/app", 0, HEAD, MergeMethod::Merge)
            .await;

        assert!(matches!(read, Err(ProviderError::InvalidRequest(_))));
        assert!(matches!(merge, Err(ProviderError::InvalidRequest(_))));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    fn check_run(name: &str, status: &str, conclusion: Value) -> Value {
        json!({
            "name": name,
            "head_sha": HEAD.to_ascii_uppercase(),
            "status": status,
            "conclusion": conclusion,
            "completed_at": "2026-11-03T09:30:00Z",
            "app": {"slug": "github-actions"},
        })
    }

    #[tokio::test]
    async fn check_runs_are_normalized() {
        let server = MockServer::start().await;
        let mut queued = check_run("lint", "queued", Value::Null);
        queued["completed_at"] = Value::Null;
        queued["app"] = Value::Null;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/commits/{HEAD}/check-runs")))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total_count": 4,
                "check_runs": [
                    check_run("build", "completed", json!("success")),
                    check_run("test", "completed", json!("failure")),
                    check_run("odd", "completed", json!("something_new")),
                    queued,
                ],
            })))
            .expect(1)
            .mount(&server)
            .await;

        let runs = adapter()
            .list_check_runs(&context(&server), "acme/app", HEAD)
            .await
            .unwrap();

        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].name, "build");
        assert_eq!(runs[0].head_sha, HEAD, "the commit is lower-cased");
        assert_eq!(runs[0].app_slug.as_deref(), Some("github-actions"));
        assert_eq!(runs[0].status, CheckStatus::Completed);
        assert_eq!(runs[0].conclusion, Some(CheckConclusion::Success));
        assert!(runs[0].completed_at.is_some());
        assert_eq!(runs[1].conclusion, Some(CheckConclusion::Failure));
        assert_eq!(runs[2].conclusion, Some(CheckConclusion::Unknown));
        assert!(!runs[2].conclusion.unwrap().is_passing());
        assert_eq!(runs[3].status, CheckStatus::Queued);
        assert_eq!(runs[3].conclusion, None);
        assert_eq!(runs[3].app_slug, None);
        assert_eq!(runs[3].completed_at, None);
    }

    #[tokio::test]
    async fn check_runs_follow_pagination_until_the_last_page() {
        let server = MockServer::start().await;
        for (page, link) in [(1, true), (2, false)] {
            let mut response = ResponseTemplate::new(200).set_body_json(json!({
                "check_runs": [check_run(&format!("check-{page}"), "completed", json!("success"))],
            }));
            if link {
                response = response
                    .insert_header("link", "<https://api.github.com/x?page=2>; rel=\"next\"");
            }
            Mock::given(method("GET"))
                .and(path(format!("/repos/acme/app/commits/{HEAD}/check-runs")))
                .and(query_param("page", page.to_string()))
                .respond_with(response)
                .expect(1)
                .mount(&server)
                .await;
        }

        let runs = adapter()
            .list_check_runs(&context(&server), "acme/app", HEAD)
            .await
            .unwrap();

        let names: Vec<_> = runs.iter().map(|run| run.name.as_str()).collect();
        assert_eq!(names, ["check-1", "check-2"]);
    }

    #[tokio::test]
    async fn too_many_check_runs_are_refused_rather_than_truncated() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/commits/{HEAD}/check-runs")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", "<https://api.github.com/x?page=2>; rel=\"next\"")
                    .set_body_json(json!({"check_runs": []})),
            )
            .mount(&server)
            .await;

        let error = adapter()
            .list_check_runs(&context(&server), "acme/app", HEAD)
            .await
            .unwrap_err();

        let ProviderError::Upstream(message) = error else {
            panic!("expected an upstream error, got {error:?}");
        };
        assert!(message.contains("500"), "{message}");
    }

    #[tokio::test]
    async fn a_response_without_check_runs_is_malformed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/commits/{HEAD}/check-runs")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;

        let error = adapter()
            .list_check_runs(&context(&server), "acme/app", HEAD)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::Upstream(_)));
    }

    async fn merge(server: &MockServer, response: ResponseTemplate) -> MergeOutcome {
        Mock::given(method("PUT"))
            .and(path("/repos/acme/app/pulls/7/merge"))
            .and(header("authorization", "Bearer tok"))
            .and(body_json(json!({"sha": HEAD, "merge_method": "squash"})))
            .respond_with(response)
            .expect(1)
            .mount(server)
            .await;
        adapter()
            .merge_pull_request(&context(server), "acme/app", 7, HEAD, MergeMethod::Squash)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn merging_pins_the_expected_head_and_reports_the_merge_commit() {
        let server = MockServer::start().await;

        let outcome = merge(
            &server,
            ResponseTemplate::new(200).set_body_json(
                json!({"sha": "cccccccccccccccccccccccccccccccccccccccc", "merged": true}),
            ),
        )
        .await;

        assert_eq!(
            outcome,
            MergeOutcome::Merged {
                merge_sha: "c".repeat(40)
            }
        );
    }

    #[tokio::test]
    async fn a_moved_head_is_an_outcome_not_an_error() {
        let server = MockServer::start().await;

        let outcome = merge(
            &server,
            ResponseTemplate::new(409).set_body_json(
                json!({"message": "Head branch was modified. Review and try the merge again."}),
            ),
        )
        .await;

        assert_eq!(outcome, MergeOutcome::HeadMoved);
    }

    #[tokio::test]
    async fn a_declined_merge_carries_the_hosts_reason() {
        let server = MockServer::start().await;

        let outcome = merge(
            &server,
            ResponseTemplate::new(405)
                .set_body_json(json!({"message": "Pull Request is not mergeable"})),
        )
        .await;

        assert_eq!(
            outcome,
            MergeOutcome::NotMergeable {
                reason: "Pull Request is not mergeable".to_owned()
            }
        );
    }

    #[tokio::test]
    async fn a_declined_merge_without_a_message_still_has_a_reason() {
        let server = MockServer::start().await;

        let outcome = merge(&server, ResponseTemplate::new(405)).await;

        assert!(matches!(outcome, MergeOutcome::NotMergeable { reason } if !reason.is_empty()));
    }

    #[tokio::test]
    async fn merge_failures_other_than_a_refusal_are_errors() {
        for (status, check) in [
            (403, "forbidden"),
            (404, "not found"),
            (401, "unauthorized"),
            (500, "upstream"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("PUT"))
                .and(path("/repos/acme/app/pulls/7/merge"))
                .respond_with(ResponseTemplate::new(status))
                .mount(&server)
                .await;

            let error = adapter()
                .merge_pull_request(&context(&server), "acme/app", 7, HEAD, MergeMethod::Merge)
                .await
                .unwrap_err();

            let matches = match status {
                403 => matches!(error, ProviderError::Forbidden),
                404 => matches!(error, ProviderError::NotFound),
                401 => matches!(error, ProviderError::Unauthorized),
                _ => matches!(error, ProviderError::Upstream(_)),
            };
            assert!(matches, "{check}: {error:?}");
        }
    }

    #[tokio::test]
    async fn a_success_that_does_not_confirm_the_merge_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/app/pulls/7/merge"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"sha": HEAD, "merged": false})),
            )
            .mount(&server)
            .await;

        let error = adapter()
            .merge_pull_request(&context(&server), "acme/app", 7, HEAD, MergeMethod::Merge)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::Upstream(_)), "{error:?}");
    }

    #[tokio::test]
    async fn merging_without_a_valid_expected_head_is_refused_without_a_request() {
        let server = MockServer::start().await;

        let error = adapter()
            .merge_pull_request(&context(&server), "acme/app", 7, "HEAD", MergeMethod::Merge)
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::InvalidRequest(_)));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    async fn mount_contents(server: &MockServer, route: &str, response: ResponseTemplate) {
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/contents{route}")))
            .and(query_param("ref", BASE))
            .and(header("authorization", "Bearer tok"))
            .respond_with(response)
            .expect(1)
            .mount(server)
            .await;
    }

    fn entry(name: &str, kind: &str) -> Value {
        json!({
            "name": name,
            "path": format!("src/{name}"),
            "type": kind,
            "size": if kind == "dir" { 0 } else { 12 },
            "sha": "c".repeat(40),
        })
    }

    fn file_json(content: &str, size: u64) -> Value {
        json!({
            "type": "file",
            "name": "lib.rs",
            "path": "src/lib.rs",
            "sha": "d".repeat(40),
            "size": size,
            "encoding": "base64",
            "content": content,
        })
    }

    #[tokio::test]
    async fn a_directory_lists_its_folders_first_then_files_by_name() {
        let server = MockServer::start().await;
        mount_contents(
            &server,
            "/src",
            ResponseTemplate::new(200).set_body_json(json!([
                entry("b.rs", "file"),
                entry("z", "dir"),
                entry("A.rs", "file"),
                entry("link", "symlink"),
                entry("vendor", "submodule"),
            ])),
        )
        .await;

        let directory = adapter()
            .read_directory(&context(&server), "acme/app", BASE, "src")
            .await
            .unwrap();

        let names: Vec<_> = directory.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["z", "A.rs", "b.rs", "link", "vendor"].map(String::from)[..]
        );
        assert!(!directory.truncated);
        let folder = &directory.entries[0];
        assert_eq!(folder.kind, magentos_contracts::CodeEntryKind::Directory);
        assert_eq!(folder.size, None);
        assert_eq!(directory.entries[2].size, Some(12));
    }

    #[tokio::test]
    async fn the_root_is_read_without_a_path() {
        let server = MockServer::start().await;
        mount_contents(
            &server,
            "",
            ResponseTemplate::new(200).set_body_json(json!([entry("README.md", "file")])),
        )
        .await;

        let directory = adapter()
            .read_directory(&context(&server), "acme/app", BASE, "")
            .await
            .unwrap();

        assert_eq!(directory.entries.len(), 1);
    }

    #[tokio::test]
    async fn a_directory_at_the_host_limit_is_reported_as_truncated() {
        let server = MockServer::start().await;
        let listed: Vec<Value> = (0..1000).map(|i| entry(&format!("f{i}"), "file")).collect();
        mount_contents(
            &server,
            "/src",
            ResponseTemplate::new(200).set_body_json(listed),
        )
        .await;

        let directory = adapter()
            .read_directory(&context(&server), "acme/app", BASE, "src")
            .await
            .unwrap();

        assert!(directory.truncated);
    }

    #[tokio::test]
    async fn a_file_is_decoded_from_the_hosts_wrapped_base64() {
        let server = MockServer::start().await;
        // "fn main() {}\n" as GitHub sends it: base64 wrapped with line breaks.
        mount_contents(
            &server,
            "/src/lib.rs",
            ResponseTemplate::new(200).set_body_json(file_json("Zm4gbWFp\nbigpIHt9Cg==\n", 13)),
        )
        .await;

        let file = adapter()
            .read_file(&context(&server), "acme/app", BASE, "src/lib.rs", 1024)
            .await
            .unwrap();

        assert_eq!(file.content.as_deref(), Some("fn main() {}\n"));
        assert_eq!(file.omitted, None);
        assert_eq!(file.size, 13);
        assert_eq!(file.sha, "d".repeat(40));
    }

    #[tokio::test]
    async fn a_file_over_the_limit_is_described_without_reading_its_content() {
        let server = MockServer::start().await;
        let mut body = file_json("", 5_000_000);
        body["encoding"] = json!("none");
        mount_contents(
            &server,
            "/src/lib.rs",
            ResponseTemplate::new(200).set_body_json(body),
        )
        .await;

        let file = adapter()
            .read_file(&context(&server), "acme/app", BASE, "src/lib.rs", 1024)
            .await
            .unwrap();

        assert_eq!(file.content, None);
        assert_eq!(
            file.omitted,
            Some(magentos_contracts::CodeOmitted::TooLarge)
        );
        assert_eq!(file.size, 5_000_000);
    }

    #[tokio::test]
    async fn a_file_that_is_not_text_is_marked_binary() {
        for encoded in [
            // A NUL byte, as in most binary formats.
            "AAEC", // 0xff 0xfe, which is not UTF-8.
            "//4=",
        ] {
            let server = MockServer::start().await;
            mount_contents(
                &server,
                "/src/lib.rs",
                ResponseTemplate::new(200).set_body_json(file_json(encoded, 3)),
            )
            .await;

            let file = adapter()
                .read_file(&context(&server), "acme/app", BASE, "src/lib.rs", 1024)
                .await
                .unwrap();

            assert_eq!(file.content, None, "{encoded}");
            assert_eq!(file.omitted, Some(magentos_contracts::CodeOmitted::Binary));
        }
    }

    #[tokio::test]
    async fn content_that_expands_past_the_limit_is_not_returned() {
        let server = MockServer::start().await;
        // The host claims 3 bytes but sends more than the limit allows.
        mount_contents(
            &server,
            "/src/lib.rs",
            ResponseTemplate::new(200).set_body_json(file_json("YWJjZGVmZ2g=", 3)),
        )
        .await;

        let file = adapter()
            .read_file(&context(&server), "acme/app", BASE, "src/lib.rs", 4)
            .await
            .unwrap();

        assert_eq!(file.content, None);
        assert_eq!(
            file.omitted,
            Some(magentos_contracts::CodeOmitted::TooLarge)
        );
    }

    #[tokio::test]
    async fn the_wrong_kind_of_path_is_a_validation_error() {
        let server = MockServer::start().await;
        mount_contents(
            &server,
            "/src",
            ResponseTemplate::new(200).set_body_json(json!([entry("a.rs", "file")])),
        )
        .await;
        let error = adapter()
            .read_file(&context(&server), "acme/app", BASE, "src", 1024)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );

        let server = MockServer::start().await;
        mount_contents(
            &server,
            "/src/lib.rs",
            ResponseTemplate::new(200).set_body_json(file_json("YQ==", 1)),
        )
        .await;
        let error = adapter()
            .read_directory(&context(&server), "acme/app", BASE, "src/lib.rs")
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );

        let server = MockServer::start().await;
        let mut link = file_json("", 0);
        link["type"] = json!("symlink");
        mount_contents(
            &server,
            "/src/lib.rs",
            ResponseTemplate::new(200).set_body_json(link),
        )
        .await;
        let error = adapter()
            .read_file(&context(&server), "acme/app", BASE, "src/lib.rs", 1024)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );

        // The root is a directory, so reading it as a file asks nothing.
        let server = MockServer::start().await;
        let error = adapter()
            .read_file(&context(&server), "acme/app", BASE, "", 1024)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_path_is_not_found() {
        let server = MockServer::start().await;
        mount_contents(
            &server,
            "/nowhere",
            ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})),
        )
        .await;

        let error = adapter()
            .read_directory(&context(&server), "acme/app", BASE, "nowhere")
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::NotFound), "{error:?}");
    }

    #[tokio::test]
    async fn unsafe_code_paths_and_refs_are_refused_without_a_request() {
        let server = MockServer::start().await;
        let adapter = adapter();
        let context = context(&server);

        for (target, commit, path) in [
            ("acme/app", BASE, "../secret"),
            ("acme/app", BASE, "/etc/passwd"),
            ("acme/app", BASE, "src//lib.rs"),
            ("acme/app", BASE, "src/./lib.rs"),
            // A branch name is not a commit: only a SHA pins the tree.
            ("acme/app", "main", "src"),
            ("acme/app", "not-a-sha", "src"),
            ("acme/../app", BASE, "src"),
        ] {
            let error = adapter
                .read_directory(&context, target, commit, path)
                .await
                .unwrap_err();
            assert!(
                matches!(error, ProviderError::InvalidRequest(_)),
                "{target} {commit} {path}: {error:?}"
            );
            let error = adapter
                .read_file(&context, target, commit, path, 1024)
                .await
                .unwrap_err();
            assert!(
                matches!(error, ProviderError::InvalidRequest(_)),
                "{target} {commit} {path}: {error:?}"
            );
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn path_segments_are_percent_encoded_and_never_reach_another_route() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/contents/dir%20x/a%3Fb%23c.rs"))
            .and(query_param("ref", BASE))
            .respond_with(ResponseTemplate::new(200).set_body_json(file_json("YQ==", 1)))
            .expect(1)
            .mount(&server)
            .await;

        let file = adapter()
            .read_file(&context(&server), "acme/app", BASE, "dir x/a?b#c.rs", 1024)
            .await
            .unwrap();

        assert_eq!(file.content.as_deref(), Some("a"));
    }
}
