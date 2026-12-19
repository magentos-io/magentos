//! Turning a feature brief into tasks.

use crate::{
    StorageError, Store,
    access::chain_in,
    command::{Executed, NewEvent, request_hash},
    duties::effective_limits,
    insert_task,
    versioned::head_in,
};
use magentos_contracts::{
    AnswerDecisionRequest, CreateTaskRequest, DocumentKind, DocumentResponse, DocumentStatus,
    FEATURE_MATERIALIZED, MaterializeFeatureRequest, MaterializeFeatureResponse, Principal,
    RepositoryId, ScopeRef, TaskId, TaskResponse, ValidationError, validate_document_name,
    validate_git_sha,
};
use magentos_domain::{
    brief::{Brief, check_materializable},
    versioning::rules,
};

const FEATURE_MATERIALIZE_SCOPE: &str = "features.materialize";
const FEATURE_ANSWER_SCOPE: &str = "features.answer";

impl Store {
    /// Records a person's answer to one decision of a brief as the brief's
    /// next revision, which is a draft again until it is approved.
    pub async fn answer_decision(
        &self,
        by: &Principal,
        name: &str,
        request: AnswerDecisionRequest,
        idempotency_key: &str,
    ) -> Result<DocumentResponse, StorageError> {
        validate_document_name(name).map_err(StorageError::InvalidRequest)?;
        if request.choice.trim().is_empty() {
            return Err(StorageError::InvalidRequest(ValidationError::Required(
                "choice",
            )));
        }
        if !matches!(by, Principal::User(_) | Principal::Operator) {
            return Err(StorageError::AccessForbidden(
                "only a person answers a decision".to_owned(),
            ));
        }
        let hash = request_hash(FEATURE_ANSWER_SCOPE, &(name, &request))?;
        let by = *by;
        let name = name.to_owned();
        self.run_command(
            FEATURE_ANSWER_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let head = head_in(
                    transaction,
                    DocumentKind::FeatureBrief,
                    request.scope,
                    &name,
                )
                .await?
                .ok_or(StorageError::DocumentNotFound)?;
                let mut brief =
                    Brief::from_document(&head.document).ok_or(StorageError::DocumentNotFound)?;
                let decision = brief
                    .decisions
                    .iter_mut()
                    .find(|decision| decision.id == request.decision_id)
                    .ok_or(StorageError::DocumentNotFound)?;
                decision.answer = Some(magentos_domain::brief::Answer {
                    choice: request.choice.clone(),
                    by: magentos_domain::brief::Decider::Person,
                    rationale: request.rationale.clone().unwrap_or_default(),
                });
                let document = serde_json::to_value(&brief)
                    .map_err(|error| StorageError::DocumentRefused(error.to_string()))?;
                let reason = format!("answered `{}`", request.decision_id);
                crate::versioned::save_in(
                    transaction,
                    &by,
                    DocumentKind::FeatureBrief,
                    request.scope,
                    &name,
                    &document,
                    None,
                    Some(request.expected_revision),
                    Some(&reason),
                    None,
                )
                .await
            },
        )
        .await
    }

    /// Creates the root task and the subtasks of an approved feature brief.
    /// The brief must be at its latest revision, approved, and pass
    /// `magentos_domain::brief::check_materializable` under the limits of the
    /// repository: every decision that asks has a person's answer, and no more
    /// decisions were taken alone than the limits allow.
    pub async fn materialize_feature(
        &self,
        by: &Principal,
        request: MaterializeFeatureRequest,
        idempotency_key: &str,
    ) -> Result<MaterializeFeatureResponse, StorageError> {
        validate_document_name(&request.name).map_err(StorageError::InvalidRequest)?;
        validate_git_sha(&request.base_sha).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(FEATURE_MATERIALIZE_SCOPE, &request)?;
        let by = *by;
        self.run_command(
            FEATURE_MATERIALIZE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let chain =
                    chain_in(transaction, ScopeRef::repository(request.repository_id.0)).await?;
                if !chain.covers(&request.scope) {
                    return Err(StorageError::InvalidRequest(
                        ValidationError::InvalidDocument(
                            "the brief's scope does not cover the repository".to_owned(),
                        ),
                    ));
                }
                let head = head_in(
                    transaction,
                    DocumentKind::FeatureBrief,
                    request.scope,
                    &request.name,
                )
                .await?
                .ok_or(StorageError::DocumentNotFound)?;
                if head.revision != request.revision {
                    return Err(StorageError::DocumentConflict(format!(
                        "the brief is at revision {}, not {}",
                        head.revision, request.revision
                    )));
                }
                if head.status != DocumentStatus::Approved {
                    return Err(StorageError::DocumentRefused(
                        "a brief is approved before it becomes tasks".to_owned(),
                    ));
                }
                rules(DocumentKind::FeatureBrief)
                    .validate(&head.document)
                    .map_err(StorageError::DocumentRefused)?;
                let brief =
                    Brief::from_document(&head.document).ok_or(StorageError::DocumentNotFound)?;
                let (limits, limits_revision) =
                    effective_limits(transaction, ScopeRef::repository(request.repository_id.0))
                        .await?;
                let problems = check_materializable(&limits, &brief);
                if !problems.is_empty() {
                    return Err(StorageError::DocumentRefused(problems.join("; ")));
                }
                let children_cap = i64::from(limits.subtasks.max_children);
                if i64::try_from(brief.tasks.len()).unwrap_or(i64::MAX) > children_cap {
                    return Err(StorageError::SplitLimit(format!(
                        "the brief has {} tasks; a task may have {children_cap}",
                        brief.tasks.len()
                    )));
                }
                let repository = RepositoryId(request.repository_id.0);
                let description = brief_description(&brief);
                let (root, root_event) = insert_task(
                    transaction,
                    CreateTaskRequest {
                        repository_id: repository,
                        title: brief.title.clone(),
                        base_sha: request.base_sha.clone(),
                        description: Some(description),
                        priority: None,
                        external_link: None,
                        assigned_agent_id: None,
                        kind: None,
                        environment: None,
                        parent_task_id: None,
                    },
                )
                .await?;
                let mut events = vec![root_event];
                let mut children: Vec<TaskResponse> = Vec::new();
                for task in &brief.tasks {
                    let (child, event) = insert_task(
                        transaction,
                        CreateTaskRequest {
                            repository_id: repository,
                            title: task.title.clone(),
                            base_sha: request.base_sha.clone(),
                            description: Some(task.description.clone()),
                            priority: Some(task.priority),
                            external_link: None,
                            assigned_agent_id: None,
                            kind: None,
                            environment: None,
                            parent_task_id: Some(root.id),
                        },
                    )
                    .await?;
                    for dependency in &task.depends_on {
                        sqlx::query(
                            "INSERT INTO task_dependencies (task_id, depends_on_task_id)
                             VALUES ($1, $2)",
                        )
                        .bind(child.id.0)
                        .bind(children[*dependency as usize].id.0)
                        .execute(&mut **transaction)
                        .await?;
                    }
                    events.push(event);
                    children.push(child);
                }
                events.push(NewEvent::new(
                    "task",
                    root.id.0,
                    FEATURE_MATERIALIZED,
                    &serde_json::json!({
                        "root": root.id,
                        "children": children.iter().map(|child| child.id).collect::<Vec<TaskId>>(),
                        "brief": {"scope": request.scope, "name": request.name,
                                  "revision": head.revision},
                        "limits_revision": limits_revision,
                        "actor": by.acting_user(),
                    }),
                )?);
                Ok(Executed {
                    response: MaterializeFeatureResponse {
                        root,
                        children,
                        brief_revision: head.revision,
                        limits_revision,
                    },
                    events,
                })
            },
        )
        .await
    }
}

/// The root task's description: the goal, then the lists that are not empty.
fn brief_description(brief: &Brief) -> String {
    use std::fmt::Write as _;
    let mut text = brief.goal.trim().to_owned();
    let mut section = |heading: &str, items: &[String]| {
        if items.is_empty() {
            return;
        }
        let _ = write!(text, "\n\n## {heading}\n");
        for item in items {
            let _ = write!(text, "\n- {item}");
        }
    };
    section("In scope", &brief.scope);
    section("Out of scope", &brief.non_goals);
    section("Acceptance criteria", &brief.criteria);
    let decided: Vec<String> = brief
        .decisions
        .iter()
        .filter_map(|decision| {
            decision
                .answer
                .as_ref()
                .map(|answer| format!("{}: {}", decision.question, answer.choice))
        })
        .collect();
    section("Decisions", &decided);
    text
}
