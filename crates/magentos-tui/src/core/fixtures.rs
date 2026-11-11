//! Sample API data for tests, at a fixed moment.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, TimeZone, Utc};
use magentos_contracts::{
    AgentId, ChangeCheckResponse, ChangeDiffResponse, ChangeId, ChangeIntegrationResponse,
    ChangeKind, ChangeLogEntry, ChangeLogEntryId, ChangeResponse, ChangeReviewResponse,
    ChangedFileResponse, DeadLetterResponse, FieldChange, InterventionDay,
    InterventionReportResponse, LeaseResponse, Mrn, ProjectId, ProjectResponse,
    PullRequestResponse, RepositoryHeadResponse, RepositoryId, RepositoryResponse, TaskId,
    TaskListItem, TaskResponse, TrackerIssue, TrackerState,
};
use serde_json::Value;
use uuid::Uuid;

/// The moment every fixture is relative to.
pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap()
}

/// A listed task created an hour ago, with a lease at epoch 2 that ends
/// `lease_ends_in` seconds from [`now`], if any.
pub fn task(title: &str, status: &str, lease_ends_in: Option<i64>) -> TaskListItem {
    TaskListItem {
        task: TaskResponse {
            id: TaskId(Uuid::new_v4()),
            repository_id: RepositoryId(Uuid::new_v4()),
            title: title.to_owned(),
            base_sha: "a".repeat(40),
            status: status.to_owned(),
            version: 1,
            created_at: now() - Duration::hours(1),
            attempts: u32::from(lease_ends_in.is_some()),
            max_attempts: 3,
        },
        lease: lease_ends_in.map(|seconds| LeaseResponse {
            holder_id: AgentId(Uuid::new_v4()),
            epoch: 2,
            expires_at: now() + Duration::seconds(seconds),
            holder_harness: None,
            holder_model: None,
            renewed_at: None,
        }),
    }
}

/// A project named `name`.
pub fn project(name: &str) -> ProjectResponse {
    let id = Uuid::new_v4();
    ProjectResponse {
        id: ProjectId(id),
        mrn: Mrn::new("project", id),
        name: name.to_owned(),
        owner: None,
        max_lease_seconds: 300,
        created_at: now(),
    }
}

/// A repository named `name` in `project`.
pub fn repository(project: ProjectId, name: &str) -> RepositoryResponse {
    let id = Uuid::new_v4();
    RepositoryResponse {
        id: RepositoryId(id),
        mrn: Mrn::new("repository", id),
        project_id: project,
        name: name.to_owned(),
        git_remote_url: format!("https://github.com/acme/{name}.git")
            .parse()
            .unwrap(),
        default_ref: "refs/heads/main".to_owned(),
        connection_id: None,
        created_at: now(),
        required_approvals: 1,
        merge_method: "merge".to_owned(),
    }
}

/// A change of `task` proposed five minutes ago.
pub fn change(task: TaskId, status: &str) -> ChangeResponse {
    ChangeResponse {
        id: ChangeId(Uuid::new_v4()),
        task_id: task,
        proposed_by: AgentId(Uuid::new_v4()),
        lease_epoch: 1,
        agent_harness: None,
        agent_model: None,
        base_sha: "a".repeat(40),
        result_sha: "b".repeat(40),
        branch: "magentos/fix-login".to_owned(),
        status: status.to_owned(),
        version: 1,
        created_at: now() - Duration::minutes(5),
    }
}

/// The integration of change `id` in `status`, with pull request #7, one
/// passing check, and `approvals` of one required approval.
pub fn integration(id: ChangeId, status: &str, approvals: usize) -> ChangeIntegrationResponse {
    ChangeIntegrationResponse {
        change_id: id,
        status: status.to_owned(),
        pull_request: Some(PullRequestResponse {
            number: 7,
            url: "https://github.com/acme/app/pull/7".to_owned(),
            target_branch: "main".to_owned(),
        }),
        checks: vec![ChangeCheckResponse {
            name: "test".to_owned(),
            commit_sha: "b".repeat(40),
            app_slug: Some("github-actions".to_owned()),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
            completed_at: Some(now() - Duration::minutes(1)),
            observed_at: now(),
        }],
        reviews: (0..approvals)
            .map(|_| ChangeReviewResponse {
                verdict: "approved".to_owned(),
                user_id: None,
                note: Some("read it".to_owned()),
                created_at: now(),
            })
            .collect(),
        required_approvals: 1,
        merge_method: "merge".to_owned(),
        merge_sha: None,
        outcome: None,
    }
}

/// A diff of two files: one with two hunks, then a binary one.
pub fn diff() -> ChangeDiffResponse {
    let file = |path: &str, patch: Option<&str>| ChangedFileResponse {
        path: path.to_owned(),
        status: "modified".to_owned(),
        additions: 2,
        deletions: 1,
        patch: patch.map(str::to_owned),
    };
    ChangeDiffResponse {
        base_sha: "a".repeat(40),
        result_sha: "b".repeat(40),
        commits: Vec::new(),
        files: vec![
            file(
                "src/login.rs",
                Some(
                    "@@ -1,2 +1,2 @@\n-let retries = 0;\n+let retries = 3;\n@@ -40 +40,2 @@\n ok\n+done",
                ),
            ),
            file("logo.png", None),
        ],
        truncated: false,
    }
}

/// `main` of `repository` at a fixed commit, read through a GitHub connection.
pub fn head(repository: RepositoryId) -> RepositoryHeadResponse {
    RepositoryHeadResponse {
        repository_id: repository,
        git_ref: "refs/heads/main".to_owned(),
        sha: "c".repeat(40),
        connection_id: magentos_contracts::ConnectionId(Uuid::nil()),
        target: "acme/app".to_owned(),
    }
}

/// Open issue `number` of `acme/app`, updated a day ago.
pub fn issue(number: u32, title: &str) -> TrackerIssue {
    TrackerIssue {
        external_id: format!("acme/app#{number}"),
        title: title.to_owned(),
        description: String::new(),
        state: TrackerState::Open,
        url: Some(format!("https://github.com/acme/app/issues/{number}")),
        labels: vec!["bug".to_owned()],
        assignees: Vec::new(),
        updated_at: Some(now() - Duration::days(1)),
        version: None,
    }
}

/// A delivery of `event_type` about `aggregate` that the worker gave up on
/// an hour ago.
pub fn dead_letter(event_type: &str, aggregate: (&str, Uuid)) -> DeadLetterResponse {
    let id = Uuid::new_v4();
    DeadLetterResponse {
        id,
        mrn: Mrn::new("delivery", id),
        destination: "io.magentos.integration".to_owned(),
        event_type: event_type.to_owned(),
        aggregate_type: aggregate.0.to_owned(),
        aggregate_id: aggregate.1,
        attempts: 8,
        last_error: Some("git host unreachable".to_owned()),
        dead_lettered_at: now() - Duration::hours(1),
    }
}

/// A report over the last days, as `(interventions, integrated)` per day,
/// ending today.
pub fn report(days: &[(u32, u32)]) -> InterventionReportResponse {
    let today = now().date_naive();
    let days: Vec<InterventionDay> = days
        .iter()
        .enumerate()
        .map(|(index, &(interventions, integrated))| InterventionDay {
            date: today - Duration::days((days.len() - 1 - index) as i64),
            interventions,
            integrated,
        })
        .collect();
    let interventions = days.iter().map(|day| day.interventions).sum::<u32>();
    let integrated = days.iter().map(|day| day.integrated).sum::<u32>();
    InterventionReportResponse {
        days,
        interventions,
        integrated,
        per_integrated: (integrated > 0).then(|| f64::from(interventions) / f64::from(integrated)),
        operations: if interventions > 0 {
            vec![magentos_contracts::InterventionCount {
                operation: "tasks.requeue".to_owned(),
                count: interventions,
            }]
        } else {
            Vec::new()
        },
    }
}

/// An entry `id` of the change log: `change` to a row of `table` filed under
/// `resources`, with `fields` as `(name, before, after)`.
pub fn entry(
    id: i64,
    table: &str,
    change: ChangeKind,
    resources: &[Uuid],
    fields: &[(&str, Value, Value)],
) -> ChangeLogEntry {
    ChangeLogEntry {
        id: ChangeLogEntryId(id),
        occurred_at: now() - Duration::minutes(1),
        transaction_id: id,
        table: table.to_owned(),
        record_key: "{}".to_owned(),
        change,
        resources: resources.to_vec(),
        actor_kind: None,
        actor: None,
        request_id: None,
        operation: None,
        before: None,
        after: None,
        delta: fields
            .iter()
            .map(|(name, before, after)| {
                let change = FieldChange {
                    before: before.clone(),
                    after: after.clone(),
                };
                ((*name).to_owned(), change)
            })
            .collect::<BTreeMap<_, _>>(),
    }
}
