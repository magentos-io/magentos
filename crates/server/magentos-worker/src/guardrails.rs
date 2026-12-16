//! Judging a change against the guardrails in force.
//!
//! The API judges at `propose`, before it records a change, and the
//! integration handler at `integrate`, before it merges. Both read what they
//! need from the Git host first and judge outside any transaction; the only
//! write is the `evaluated` event, queued once per decision.

use std::collections::BTreeMap;

use magentos_contracts::{
    CheckStatus, GuardrailActor, GuardrailDecisionResponse, GuardrailEvaluated,
    GuardrailNodeResult, GuardrailRuleResult, GuardrailSet, GuardrailVerdict, GuardrailVersion,
    Moment, NodeVerdict, TaskId,
};
use magentos_domain::guardrails::{self, Decision, Facts, NodeResult, Verdict};
use magentos_providers::{GitHostAdapter, ProviderError, TrackerContext};
use magentos_storage::{StorageError, Store};
use thiserror::Error;

/// Why a change could not be judged.
#[derive(Debug, Error)]
pub enum JudgeError {
    /// The database failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// The Git host failed.
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// What is judged: the change and the moment.
pub struct Subject<'a> {
    /// The task.
    pub task_id: TaskId,
    /// The moment.
    pub moment: Moment,
    /// The ref the change lands on.
    pub target_ref: &'a str,
    /// The task's base commit.
    pub base_sha: &'a str,
    /// The change's result commit.
    pub result_sha: &'a str,
    /// What the checks of the result reported; empty before they exist.
    pub checks: BTreeMap<String, CheckStatus>,
}

/// Judges `subject` against the guardrails in force for its task, queues the
/// `evaluated` event, and returns the decision; `None` when no guardrail is
/// in force, which costs no call to the host.
///
/// A comparison the host truncated cannot be judged by path or size, so it is
/// denied: a guardrail fails closed.
pub async fn judge(
    store: &Store,
    adapter: &dyn GitHostAdapter,
    context: &TrackerContext,
    repository: &str,
    subject: Subject<'_>,
) -> Result<Option<GuardrailDecisionResponse>, JudgeError> {
    let in_force = store.task_guardrails(subject.task_id).await?;
    if in_force.is_empty() {
        return Ok(None);
    }
    let comparison = adapter
        .compare(context, repository, subject.base_sha, subject.result_sha)
        .await?;
    let facts = Facts {
        moment: subject.moment,
        target_ref: subject.target_ref.to_owned(),
        lines_changed: comparison
            .files
            .iter()
            .map(|file| file.additions.saturating_add(file.deletions))
            .fold(0u64, u64::saturating_add)
            .try_into()
            .unwrap_or(u32::MAX),
        paths: comparison.files.into_iter().map(|file| file.path).collect(),
        actor: GuardrailActor::Agent,
        checks: subject.checks,
    };
    let sets: Vec<&GuardrailSet> = in_force.iter().map(|set| &set.document).collect();
    let mut response = decision_response(guardrails::evaluate(&sets, &facts));
    if comparison.truncated && !matches!(response.verdict, GuardrailVerdict::Deny { .. }) {
        response.verdict = GuardrailVerdict::Deny {
            guardrails: vec![
                "the change is too large for the host to list, so it cannot be judged".to_owned(),
            ],
        };
    }
    store
        .record_guardrail_evaluation(
            GuardrailEvaluated {
                task_id: subject.task_id,
                moment: subject.moment,
                versions: in_force
                    .iter()
                    .map(|set| GuardrailVersion {
                        scope: set.scope,
                        scope_id: set.scope_id,
                        version: set.version,
                    })
                    .collect(),
                decision: response.clone(),
            },
            &format!(
                "guardrail-evaluated:{}:{:?}:{}",
                subject.task_id.0, subject.moment, subject.result_sha
            ),
        )
        .await?;
    Ok(Some(response))
}

/// A decision as the API and the event report it.
pub fn decision_response(decision: Decision) -> GuardrailDecisionResponse {
    GuardrailDecisionResponse {
        verdict: match decision.verdict {
            Verdict::Allow => GuardrailVerdict::Allow,
            Verdict::Warn(guardrails) => GuardrailVerdict::Warn { guardrails },
            Verdict::Require {
                approvals,
                humans,
                agents,
                checks,
            } => GuardrailVerdict::Require {
                approvals,
                humans,
                agents,
                checks,
            },
            Verdict::Deny(guardrails) => GuardrailVerdict::Deny { guardrails },
        },
        rules: decision
            .rules
            .into_iter()
            .map(|rule| GuardrailRuleResult {
                name: rule.name,
                evaluated: rule.evaluated,
                applied: rule.applied,
                nodes: rule
                    .nodes
                    .into_iter()
                    .map(|node| GuardrailNodeResult {
                        path: node.path,
                        kind: node.kind.to_owned(),
                        result: match node.result {
                            NodeResult::Matched => NodeVerdict::Matched,
                            NodeResult::NotMatched => NodeVerdict::NotMatched,
                            NodeResult::Skipped => NodeVerdict::Skipped,
                        },
                    })
                    .collect(),
            })
            .collect(),
    }
}
