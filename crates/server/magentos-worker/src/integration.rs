//! Integration of proposed changes through the Git host's pull requests.
//!
//! One routine serves both events that can move a change forward:
//! `io.magentos.change.proposed.v1`, queued when an agent proposes, and
//! `io.magentos.change.approved.v1`, queued when an approval completes the
//! repository's policy on a change that already passed its checks. Each run
//! reconciles with the host before acting, so a redelivery or a run that raced
//! another is harmless:
//!
//! 1. Find the change's pull request, or open one into the target branch.
//! 2. End the change if the pull request was merged or closed by hand, if its
//!    head is no longer the proposed result, or if the host reports conflicts.
//! 3. Record the latest run of each check on the result as evidence. A failed
//!    check rejects the change; checks still running postpone the delivery.
//! 4. Merge, pinned to the result commit, once the evidence passed and the
//!    change has the approvals the repository requires.
//!
//! Every host call happens outside any transaction; storage locks the change
//! for each write and reports the approvals it saw under that lock.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::Utc;
use magentos_contracts::{ChangeId, GuardrailVerdict, Moment, Mrn, PullRequestResponse};
use magentos_domain::ChangeStatus;
use magentos_providers::{
    CheckConclusion, CheckRun, CheckStatus, GitHostAdapter, GitHostRegistry, MergeMethod,
    MergeOutcome, NewPullRequest, ProviderError, PullRequest, PullRequestState, TrackerContext,
};
use magentos_storage::{Ending, IntegrationTarget, ObservedCheck, Standing, StorageError, Store};

use crate::{
    Handler, HandlerError, OutboxDelivery,
    guardrails::{self, JudgeError},
};

/// Event queued when an agent proposes a change.
pub const CHANGE_PROPOSED: &str = "io.magentos.change.proposed.v1";
/// Event queued when an approval completes a validated change's policy.
pub const CHANGE_APPROVED: &str = "io.magentos.change.approved.v1";
/// Event queued when a test or a review of a change is final.
pub const CHANGE_TEST_RECORDED: &str = "io.magentos.change.test_recorded.v1";
/// Event queued when an agent reviewed a change.
pub const CHANGE_AGENT_REVIEWED: &str = "io.magentos.change.agent_reviewed.v1";
/// How long a verification report waits for the change's pull request.
const VERIFICATION_WAIT: Duration = Duration::from_secs(5);
/// How long to wait before looking at running checks again.
const CHECK_POLL: Duration = Duration::from_secs(30);
/// How long a change may wait for its first check to appear before it is
/// treated as having none: CI usually reports within seconds of a push.
const FIRST_CHECK_GRACE: chrono::Duration = chrono::Duration::minutes(2);

/// The integration handlers, one per event type they serve.
pub fn integration_handlers(store: Store, git_hosts: GitHostRegistry) -> Vec<Arc<dyn Handler>> {
    let integrator = Arc::new(Integrator { store, git_hosts });
    [
        CHANGE_PROPOSED,
        CHANGE_APPROVED,
        CHANGE_TEST_RECORDED,
        CHANGE_AGENT_REVIEWED,
    ]
    .into_iter()
    .map(|event_type| {
        Arc::new(Integration {
            event_type,
            integrator: integrator.clone(),
        }) as Arc<dyn Handler>
    })
    .collect()
}

struct Integration {
    event_type: &'static str,
    integrator: Arc<Integrator>,
}

#[async_trait]
impl Handler for Integration {
    fn event_type(&self) -> &'static str {
        self.event_type
    }

    async fn handle(&self, delivery: &OutboxDelivery) -> Result<(), HandlerError> {
        // Every event is filed under the change it concerns.
        let change_id = ChangeId(delivery.event.aggregate_id);
        // A report of verification waits for the pull request the proposal
        // opens, so the two never open one each.
        if matches!(
            self.event_type,
            CHANGE_TEST_RECORDED | CHANGE_AGENT_REVIEWED
        ) {
            match self.integrator.store.integration_target(change_id).await {
                Ok(target) if is_open(&target) && target.pull_request.is_none() => {
                    return Err(HandlerError::NotYet {
                        after: VERIFICATION_WAIT,
                        reason: "the pull request is not open yet".to_owned(),
                    });
                }
                Ok(_) | Err(StorageError::ChangeNotFound) => {}
                Err(error) => return Err(retryable(error)),
            }
        }
        self.integrator.integrate(change_id).await
    }
}

struct Integrator {
    store: Store,
    git_hosts: GitHostRegistry,
}

/// What the checks on a result commit say.
#[derive(Debug, Eq, PartialEq)]
pub enum Evidence {
    /// Every check finished and passed, or the repository runs none.
    Passed,
    /// Some checks have not finished.
    Pending(usize),
    /// A check finished without passing.
    Failed { name: String, conclusion: String },
}

/// Reads the latest run of each check on a result commit. With no check at
/// all, the result waits while `first_check_due` is false, then passes.
pub fn evidence(runs: &[CheckRun], first_check_due: bool) -> Evidence {
    if let Some(run) = runs.iter().find(|run| {
        run.status == CheckStatus::Completed && !run.conclusion.is_some_and(|c| c.is_passing())
    }) {
        return Evidence::Failed {
            name: run.name.clone(),
            conclusion: conclusion_name(run.conclusion)
                .unwrap_or("unknown")
                .to_owned(),
        };
    }
    let pending = runs
        .iter()
        .filter(|run| run.status != CheckStatus::Completed)
        .count();
    if pending > 0 {
        Evidence::Pending(pending)
    } else if runs.is_empty() && !first_check_due {
        Evidence::Pending(0)
    } else {
        Evidence::Passed
    }
}

impl Integrator {
    async fn integrate(&self, change_id: ChangeId) -> Result<(), HandlerError> {
        let target = match self.store.integration_target(change_id).await {
            Ok(target) => target,
            // Deleted with its task: nothing is left to integrate.
            Err(StorageError::ChangeNotFound) => return Ok(()),
            Err(error) => return Err(retryable(error)),
        };
        if !is_open(&target) {
            return Ok(());
        }
        let Some(connection_id) = target.connection_id else {
            return self
                .end(
                    change_id,
                    Ending::Stale {
                        reason: "the repository has no connection to its Git host".to_owned(),
                    },
                )
                .await;
        };
        let credential = self
            .store
            .connection_credential(connection_id)
            .await
            .map_err(retryable)?;
        let adapter = self
            .git_hosts
            .get(credential.provider.as_str())
            .map_err(permanent)?;
        let context = TrackerContext::new(
            credential.auth_method,
            credential.provider_config.clone(),
            credential.secret().map(str::to_owned),
        );
        let host = Host {
            adapter: adapter.as_ref(),
            context: &context,
            repository: adapter
                .repository_target(&target.git_remote_url)
                .map_err(permanent)?,
        };

        let pull = self.pull_request(&host, &target).await?;
        match pull.state {
            PullRequestState::Merged => return self.merged(&host, &target, &pull).await,
            PullRequestState::Closed => {
                return self
                    .end(
                        change_id,
                        Ending::Rejected {
                            reason: format!("pull request #{} was closed", pull.number),
                        },
                    )
                    .await;
            }
            PullRequestState::Open => {}
        }
        let standing = self
            .store
            .record_pull_request(
                change_id,
                &PullRequestResponse {
                    number: pull.number,
                    url: pull.url.clone(),
                    target_branch: pull.base_branch.clone(),
                },
            )
            .await
            .map_err(retryable)?;
        if !standing.status.is_open() {
            return Ok(());
        }
        let result_sha = &target.change.result_sha;
        if !pull.head_sha.eq_ignore_ascii_case(result_sha) {
            return self
                .end(
                    change_id,
                    Ending::Stale {
                        reason: format!(
                            "the branch moved to {} after {} was proposed",
                            short(&pull.head_sha),
                            short(result_sha)
                        ),
                    },
                )
                .await;
        }
        if pull.mergeable == Some(false) {
            return self
                .end(
                    change_id,
                    Ending::Stale {
                        reason: format!(
                            "pull request #{} conflicts with {}",
                            pull.number, pull.base_branch
                        ),
                    },
                )
                .await;
        }

        let runs = host
            .adapter
            .list_check_runs(host.context, &host.repository, result_sha)
            .await
            .map_err(provider)?;
        let first_check_due = Utc::now() - target.change.created_at >= FIRST_CHECK_GRACE;
        let evidence = evidence(&runs, first_check_due);
        let observed: Vec<ObservedCheck> = runs.iter().map(observed).collect();
        let standing = self
            .store
            .record_checks(change_id, &observed, evidence == Evidence::Passed)
            .await
            .map_err(retryable)?;
        match evidence {
            Evidence::Failed { name, conclusion } => {
                return self
                    .end(
                        change_id,
                        Ending::Rejected {
                            reason: format!("check {name} concluded {conclusion}"),
                        },
                    )
                    .await;
            }
            Evidence::Pending(count) => {
                return Err(HandlerError::NotYet {
                    after: CHECK_POLL,
                    reason: if count == 0 {
                        "no check has reported yet".to_owned()
                    } else {
                        format!("{count} checks still running")
                    },
                });
            }
            Evidence::Passed => {}
        }
        // The tests and reviews the scopes ask for send a change back when
        // they fail, with what they found.
        if let Some(reason) = &standing.verification_failure {
            return self
                .end(
                    change_id,
                    Ending::Rejected {
                        reason: format!("verification failed: {reason}"),
                    },
                )
                .await;
        }
        // The guardrails in force judge the change before it merges: a denial
        // rejects it, and a requirement waits for the approvals or checks.
        let checks = runs
            .iter()
            .map(|run| {
                let status = match (run.status, run.conclusion) {
                    (CheckStatus::Completed, Some(CheckConclusion::Success)) => {
                        magentos_contracts::CheckStatus::Passed
                    }
                    (CheckStatus::Completed, _) => magentos_contracts::CheckStatus::Failed,
                    _ => magentos_contracts::CheckStatus::Missing,
                };
                (run.name.clone(), status)
            })
            .collect();
        let judged = guardrails::judge(
            &self.store,
            host.adapter,
            host.context,
            &host.repository,
            guardrails::Subject {
                task_id: target.change.task_id,
                moment: Moment::Integrate,
                target_ref: &target.default_ref,
                base_sha: &target.change.base_sha,
                result_sha,
                checks,
            },
        )
        .await
        .map_err(|error| match error {
            JudgeError::Storage(error) => retryable(error),
            JudgeError::Provider(error) => provider(error),
        })?;
        match judged.map(|decision| decision.verdict) {
            Some(GuardrailVerdict::Deny { guardrails }) => {
                return self
                    .end(
                        change_id,
                        Ending::Rejected {
                            reason: format!("refused by guardrail: {}", guardrails.join(", ")),
                        },
                    )
                    .await;
            }
            Some(GuardrailVerdict::Require {
                approvals,
                humans,
                agents,
                checks,
            }) => {
                if let Some(shortfall) = magentos_domain::guardrails::approval_shortfall(
                    (approvals, humans, agents),
                    standing.approvals_by_kind,
                ) {
                    return Err(HandlerError::NotYet {
                        after: CHECK_POLL,
                        reason: format!("a guardrail requires approvals: {shortfall}"),
                    });
                }
                let missing: Vec<&String> = checks
                    .iter()
                    .filter(|name| {
                        !runs.iter().any(|run| {
                            &run.name == *name
                                && run.status == CheckStatus::Completed
                                && run.conclusion == Some(CheckConclusion::Success)
                        })
                    })
                    .collect();
                if !missing.is_empty() {
                    return Err(HandlerError::NotYet {
                        after: CHECK_POLL,
                        reason: format!(
                            "a guardrail requires the check(s) {}",
                            missing
                                .iter()
                                .map(|name| name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    });
                }
            }
            _ => {}
        }
        if !standing.may_merge() {
            // The approval that completes the policy queues the merge.
            return Ok(());
        }
        self.merge(&host, &target, &pull, standing).await
    }

    /// The change's pull request: the one recorded, else the open one for its
    /// branch, else a new one.
    async fn pull_request(
        &self,
        host: &Host<'_>,
        target: &IntegrationTarget,
    ) -> Result<PullRequest, HandlerError> {
        if let Some(recorded) = &target.pull_request {
            return host
                .adapter
                .get_pull_request(host.context, &host.repository, recorded.number)
                .await
                .map_err(provider);
        }
        let found = host
            .adapter
            .find_pull_request(host.context, &host.repository, &target.change.branch)
            .await
            .map_err(provider)?;
        // A closed one belongs to an earlier attempt on the same branch.
        if let Some(found) = found.filter(|pull| {
            pull.state == PullRequestState::Open && pull.base_branch == target.target_branch()
        }) {
            return Ok(found);
        }
        let change = &target.change;
        host.adapter
            .create_pull_request(
                host.context,
                &host.repository,
                &NewPullRequest {
                    branch: change.branch.clone(),
                    base_branch: target.target_branch().to_owned(),
                    title: target.task_title.chars().take(256).collect(),
                    body: format!(
                        "Proposed through Magentos as {}.\n\n\
                     Task: {}\nBase: {}\nResult: {}\n\n\
                     Magentos merges this pull request at {} once its checks pass and it has \
                     {} approval(s).",
                        Mrn::new("change", change.id.0).as_str(),
                        Mrn::new("task", change.task_id.0).as_str(),
                        change.base_sha,
                        change.result_sha,
                        short(&change.result_sha),
                        target.required_approvals,
                    ),
                },
            )
            .await
            .map_err(provider)
    }

    async fn merge(
        &self,
        host: &Host<'_>,
        target: &IntegrationTarget,
        pull: &PullRequest,
        standing: Standing,
    ) -> Result<(), HandlerError> {
        let change_id = target.change.id;
        tracing::info!(
            change = Mrn::new("change", change_id.0).as_str(),
            pull_request = pull.number,
            approvals = standing.approvals,
            "merging"
        );
        let outcome = host
            .adapter
            .merge_pull_request(
                host.context,
                &host.repository,
                pull.number,
                &target.change.result_sha,
                merge_method(&target.merge_method),
            )
            .await
            .map_err(provider)?;
        let ending = match outcome {
            MergeOutcome::Merged { merge_sha } => Ending::Integrated { merge_sha },
            MergeOutcome::HeadMoved => Ending::Stale {
                reason: "the branch moved before the merge".to_owned(),
            },
            MergeOutcome::NotMergeable { reason } => {
                // A run that raced this one may have merged it already.
                let now = host
                    .adapter
                    .get_pull_request(host.context, &host.repository, pull.number)
                    .await
                    .map_err(provider)?;
                match (now.state, now.merge_commit_sha) {
                    (PullRequestState::Merged, Some(merge_sha)) => Ending::Integrated { merge_sha },
                    _ => Ending::Stale {
                        reason: format!("the host declined the merge: {reason}"),
                    },
                }
            }
        };
        self.end(change_id, ending).await
    }

    /// Settles a change whose pull request is already merged: by this
    /// worker before a crash, or by hand on the host. Only a change whose
    /// evidence passed is integrated; one merged before its checks passed is
    /// recorded as stale, so the operator sees that it bypassed Magentos.
    async fn merged(
        &self,
        host: &Host<'_>,
        target: &IntegrationTarget,
        pull: &PullRequest,
    ) -> Result<(), HandlerError> {
        let change_id = target.change.id;
        let merge_sha = pull.merge_commit_sha.clone().ok_or_else(|| {
            HandlerError::Retryable(
                "the pull request is merged but its merge commit is unknown".to_owned(),
            )
        })?;
        let runs = host
            .adapter
            .list_check_runs(host.context, &host.repository, &target.change.result_sha)
            .await
            .map_err(provider)?;
        let passed = evidence(&runs, true) == Evidence::Passed;
        let observed: Vec<ObservedCheck> = runs.iter().map(observed).collect();
        self.store
            .record_checks(change_id, &observed, passed)
            .await
            .map_err(retryable)?;
        let ending = if passed {
            Ending::Integrated { merge_sha }
        } else {
            Ending::Stale {
                reason: format!(
                    "pull request #{} was merged on the host as {} before its checks passed",
                    pull.number,
                    short(&merge_sha)
                ),
            }
        };
        self.end(change_id, ending).await
    }

    async fn end(&self, change_id: ChangeId, ending: Ending) -> Result<(), HandlerError> {
        tracing::info!(
            change = Mrn::new("change", change_id.0).as_str(),
            ?ending,
            "change ended"
        );
        self.store
            .end_change(change_id, &ending)
            .await
            .map(|_| ())
            .map_err(retryable)
    }
}

struct Host<'a> {
    adapter: &'a dyn GitHostAdapter,
    context: &'a TrackerContext,
    repository: String,
}

fn is_open(target: &IntegrationTarget) -> bool {
    ChangeStatus::parse(&target.change.status).is_ok_and(ChangeStatus::is_open)
}

fn merge_method(name: &str) -> MergeMethod {
    match name {
        "squash" => MergeMethod::Squash,
        "rebase" => MergeMethod::Rebase,
        _ => MergeMethod::Merge,
    }
}

fn observed(run: &CheckRun) -> ObservedCheck {
    ObservedCheck {
        name: run.name.clone(),
        commit_sha: run.head_sha.clone(),
        app_slug: run.app_slug.clone(),
        status: match run.status {
            CheckStatus::Queued => "queued",
            CheckStatus::InProgress => "in_progress",
            CheckStatus::Completed => "completed",
        },
        conclusion: conclusion_name(run.conclusion),
        completed_at: run.completed_at,
    }
}

fn conclusion_name(conclusion: Option<CheckConclusion>) -> Option<&'static str> {
    Some(match conclusion? {
        CheckConclusion::Success => "success",
        CheckConclusion::Failure => "failure",
        CheckConclusion::Neutral => "neutral",
        CheckConclusion::Cancelled => "cancelled",
        CheckConclusion::Skipped => "skipped",
        CheckConclusion::TimedOut => "timed_out",
        CheckConclusion::ActionRequired => "action_required",
        CheckConclusion::Stale => "stale",
        CheckConclusion::Unknown => "unknown",
    })
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

fn retryable(error: StorageError) -> HandlerError {
    HandlerError::Retryable(error.to_string())
}

fn permanent(error: ProviderError) -> HandlerError {
    HandlerError::Permanent(error.to_string())
}

/// A host refusal of a well-formed request will not pass by retrying; the
/// rest, such as an unreachable host or a rate limit, may.
fn provider(error: ProviderError) -> HandlerError {
    match error {
        ProviderError::InvalidRequest(_) | ProviderError::Unsupported(_) => permanent(error),
        error => HandlerError::Retryable(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use magentos_providers::{CheckConclusion, CheckRun, CheckStatus};

    use super::{Evidence, evidence};

    fn run(name: &str, status: CheckStatus, conclusion: Option<CheckConclusion>) -> CheckRun {
        CheckRun {
            name: name.to_owned(),
            head_sha: "b".repeat(40),
            app_slug: Some("github-actions".to_owned()),
            status,
            conclusion,
            completed_at: None,
        }
    }

    #[test]
    fn one_failed_check_fails_the_evidence_even_while_others_run() {
        let runs = [
            run("lint", CheckStatus::InProgress, None),
            run(
                "test",
                CheckStatus::Completed,
                Some(CheckConclusion::TimedOut),
            ),
        ];

        assert_eq!(
            evidence(&runs, true),
            Evidence::Failed {
                name: "test".to_owned(),
                conclusion: "timed_out".to_owned()
            }
        );
    }

    #[test]
    fn running_checks_keep_the_evidence_pending() {
        let runs = [
            run(
                "lint",
                CheckStatus::Completed,
                Some(CheckConclusion::Success),
            ),
            run("test", CheckStatus::Queued, None),
        ];

        assert_eq!(evidence(&runs, true), Evidence::Pending(1));
    }

    #[test]
    fn passing_conclusions_pass_and_no_checks_pass_once_the_grace_is_over() {
        let runs = [
            run(
                "lint",
                CheckStatus::Completed,
                Some(CheckConclusion::Success),
            ),
            run(
                "docs",
                CheckStatus::Completed,
                Some(CheckConclusion::Skipped),
            ),
        ];

        assert_eq!(evidence(&runs, false), Evidence::Passed);
        assert_eq!(evidence(&[], false), Evidence::Pending(0));
        assert_eq!(evidence(&[], true), Evidence::Passed);
    }
}
