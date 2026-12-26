//! Versioned documents: saves, history, rollback, approval, and proposals for
//! every kind (see `magentos_contracts::versioning` and
//! `magentos_domain::versioning`).
//!
//! A save that changes a document makes the next revision, and the database
//! trigger `snapshot_document` writes it into `document_revisions` in the same
//! transaction. Saves check the caller's `io.magentos.document.manage` at the
//! scope, the kind's rules, the scopes above (a locked document cannot be
//! changed, a narrower one may only narrow), and the revision the author saw.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AnswerProposalRequest, DOCUMENT_PROPOSAL_ANSWERED, DOCUMENT_PROPOSED, DOCUMENT_REVISED,
    DOCUMENT_STATUS_CHANGED, DocumentKey, DocumentKind, DocumentProposalStatus, DocumentResponse,
    DocumentStatus, ListRevisionsResponse, MAX_REVISION_PAGE, Principal, ProposalResponse,
    ProposeDocumentRequest, RevisionDiffResponse, RevisionResponse, RevisionSummary,
    RollbackDocumentRequest, SaveDocumentRequest, ScopeRef, SetDocumentStatusRequest,
    ValidationError, access_capability, capability, validate_document_name,
    validate_document_shape, validate_reason, validate_save_document,
};
use magentos_domain::versioning::{Layer, check_save, content_hash, diff, rules};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    access::{chain_in, snapshot_in},
    command::{Audited, Executed, NewEvent, request_hash},
};

const DOCUMENT_SAVE_SCOPE: &str = "documents.save";
const DOCUMENT_ROLLBACK_SCOPE: &str = "documents.rollback";
const DOCUMENT_STATUS_SCOPE: &str = "documents.status";
const DOCUMENT_PROPOSE_SCOPE: &str = "documents.propose";
const DOCUMENT_ANSWER_SCOPE: &str = "documents.answer";

#[derive(FromRow)]
struct HeadRow {
    kind: String,
    scope: String,
    scope_id: Uuid,
    name: String,
    revision: i64,
    document: Json<serde_json::Value>,
    content_hash: String,
    status: String,
    enforced: bool,
    updated_by: Option<Uuid>,
    updated_at: DateTime<Utc>,
}

const HEAD_COLUMNS: &str = "kind, scope, scope_id, name, revision, document, content_hash, \
                            status, enforced, updated_by, updated_at";

impl HeadRow {
    fn into_response(self) -> Result<DocumentResponse, StorageError> {
        let kind = DocumentKind::parse(&self.kind).ok_or(StorageError::DocumentNotFound)?;
        let scope = parse_scope(&self.scope, self.scope_id)?;
        Ok(DocumentResponse {
            key: DocumentKey {
                kind,
                scope,
                name: self.name,
            },
            revision: self.revision,
            status: DocumentStatus::parse(&self.status).unwrap_or_default(),
            enforced: self.enforced,
            content_hash: self.content_hash,
            document: self.document.0,
            updated_by: self.updated_by,
            updated_at: Some(self.updated_at),
        })
    }
}

fn parse_scope(scope: &str, scope_id: Uuid) -> Result<ScopeRef, StorageError> {
    let scope = magentos_contracts::Scope::parse(scope).ok_or(StorageError::DocumentNotFound)?;
    Ok(ScopeRef::from_key(scope, scope_id))
}

#[derive(FromRow)]
struct RevisionRow {
    revision: i64,
    document: Json<serde_json::Value>,
    content_hash: String,
    status: String,
    author: Option<Uuid>,
    reason: Option<String>,
    restored_from: Option<i64>,
    created_at: DateTime<Utc>,
}

const REVISION_COLUMNS: &str =
    "revision, document, content_hash, status, author, reason, restored_from, created_at";

impl RevisionRow {
    fn summary(&self) -> RevisionSummary {
        RevisionSummary {
            revision: self.revision,
            status: DocumentStatus::parse(&self.status).unwrap_or_default(),
            content_hash: self.content_hash.clone(),
            author: self.author,
            reason: self.reason.clone(),
            restored_from: self.restored_from,
            created_at: self.created_at,
        }
    }
}

#[derive(FromRow)]
struct ProposalRow {
    id: Uuid,
    kind: String,
    scope: String,
    scope_id: Uuid,
    name: String,
    base_revision: i64,
    document: Json<serde_json::Value>,
    reason: Option<String>,
    proposed_by: Option<Uuid>,
    status: String,
    accepted_revision: Option<i64>,
    created_at: DateTime<Utc>,
}

const PROPOSAL_COLUMNS: &str = "id, kind, scope, scope_id, name, base_revision, document, \
                                reason, proposed_by, status, accepted_revision, created_at";

impl ProposalRow {
    fn into_response(self) -> Result<ProposalResponse, StorageError> {
        Ok(ProposalResponse {
            id: self.id,
            key: DocumentKey {
                kind: DocumentKind::parse(&self.kind).ok_or(StorageError::DocumentNotFound)?,
                scope: parse_scope(&self.scope, self.scope_id)?,
                name: self.name,
            },
            base_revision: self.base_revision,
            document: self.document.0,
            reason: self.reason,
            proposed_by: self.proposed_by,
            status: match self.status.as_str() {
                "accepted" => DocumentProposalStatus::Accepted,
                "rejected" => DocumentProposalStatus::Rejected,
                _ => DocumentProposalStatus::Open,
            },
            accepted_revision: self.accepted_revision,
            created_at: self.created_at,
        })
    }
}

fn invalid(error: ValidationError) -> StorageError {
    StorageError::InvalidRequest(error)
}

async fn require_manage(
    transaction: &mut PgConnection,
    by: &Principal,
    scope: ScopeRef,
) -> Result<magentos_contracts::ScopeChain, StorageError> {
    let chain = chain_in(transaction, scope).await?;
    // A person edits their own layer without anyone's grant.
    if scope.scope == magentos_contracts::Scope::User
        && by.acting_user().is_some_and(|user| user.0 == scope.key())
        && !matches!(by, Principal::Agent(_))
    {
        return Ok(chain);
    }
    let snapshot = snapshot_in(
        transaction,
        by,
        magentos_domain::access::Registry::built_in(),
    )
    .await?;
    if !snapshot
        .access()
        .decide(
            by,
            access_capability::DOCUMENT_MANAGE,
            &magentos_contracts::Params::none(),
            &chain,
        )
        .allowed
    {
        return Err(StorageError::AccessForbidden(format!(
            "documents need {} here",
            capability::DOCUMENT_MANAGE
        )));
    }
    Ok(chain)
}

async fn lock(
    transaction: &mut PgConnection,
    kind: DocumentKind,
    scope: ScopeRef,
    name: &str,
) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "document:{}:{}:{}:{name}",
            kind.as_str(),
            scope.scope.as_str(),
            scope.key()
        ))
        .execute(transaction)
        .await?;
    Ok(())
}

pub(crate) async fn head_in(
    connection: &mut PgConnection,
    kind: DocumentKind,
    scope: ScopeRef,
    name: &str,
) -> Result<Option<DocumentResponse>, StorageError> {
    let row: Option<HeadRow> = sqlx::query_as(&format!(
        "SELECT {HEAD_COLUMNS} FROM documents
         WHERE kind = $1 AND scope = $2 AND scope_id = $3 AND name = $4"
    ))
    .bind(kind.as_str())
    .bind(scope.scope.as_str())
    .bind(scope.key())
    .bind(name)
    .fetch_optional(connection)
    .await?;
    row.map(HeadRow::into_response).transpose()
}

/// The approved documents of `kind` and `name` in the scopes above `scope`,
/// widest first, as the layers `scope`'s save is checked against.
pub(crate) async fn layers_in(
    connection: &mut PgConnection,
    kind: DocumentKind,
    chain: &magentos_contracts::ScopeChain,
    scope: ScopeRef,
    name: &str,
) -> Result<Vec<Layer>, StorageError> {
    let mut layers = Vec::new();
    for parent in chain
        .0
        .iter()
        .copied()
        .filter(|candidate| *candidate != scope)
    {
        if let Some(head) = head_in(connection, kind, parent, name).await?
            && head.status == DocumentStatus::Approved
        {
            layers.push(Layer {
                scope: parent.scope,
                document: head.document,
                enforced: head.enforced,
            });
        }
    }
    Ok(layers)
}

/// Writes the head, which the trigger turns into a revision. `restored_from`
/// and `reason` travel to the trigger as transaction-local settings.
#[expect(
    clippy::too_many_arguments,
    reason = "a head write names the whole row once, and a struct would only rename the arguments"
)]
async fn write_head(
    transaction: &mut PgConnection,
    by: &Principal,
    kind: DocumentKind,
    scope: ScopeRef,
    name: &str,
    document: &serde_json::Value,
    enforced: bool,
    reason: Option<&str>,
    restored_from: Option<i64>,
) -> Result<DocumentResponse, StorageError> {
    sqlx::query("SELECT set_config('magentos.document_reason', $1, true)")
        .bind(reason.unwrap_or(""))
        .execute(&mut *transaction)
        .await?;
    sqlx::query("SELECT set_config('magentos.document_restored_from', $1, true)")
        .bind(
            restored_from
                .map(|revision| revision.to_string())
                .unwrap_or_default(),
        )
        .execute(&mut *transaction)
        .await?;
    let row: HeadRow = sqlx::query_as(&format!(
        "INSERT INTO documents
            (kind, scope, scope_id, name, revision, document, content_hash, status, enforced,
             updated_by)
         VALUES ($1, $2, $3, $4, 1, $5, $6, $9, $7, $8)
         ON CONFLICT (kind, scope, scope_id, name) DO UPDATE SET
            revision = documents.revision + 1,
            document = EXCLUDED.document,
            content_hash = EXCLUDED.content_hash,
            status = EXCLUDED.status,
            enforced = EXCLUDED.enforced,
            updated_by = EXCLUDED.updated_by,
            updated_at = now()
         RETURNING {HEAD_COLUMNS}"
    ))
    .bind(kind.as_str())
    .bind(scope.scope.as_str())
    .bind(scope.key())
    .bind(name)
    .bind(Json(document))
    .bind(content_hash(document))
    .bind(enforced)
    .bind(by.actor_id())
    .bind(if kind.needs_approval() {
        "draft"
    } else {
        "approved"
    })
    .fetch_one(transaction)
    .await?;
    row.into_response()
}

fn revised_event(by: &Principal, response: &DocumentResponse) -> Result<NewEvent, StorageError> {
    NewEvent::new(
        "document",
        response.key.scope.key(),
        DOCUMENT_REVISED_EVENT,
        &Audited::new(by.acting_user(), &RevisedPayload::from(response)),
    )
}

const DOCUMENT_REVISED_EVENT: &str = DOCUMENT_REVISED;

#[derive(serde::Serialize)]
struct RevisedPayload {
    key: DocumentKey,
    revision: i64,
    content_hash: String,
    enforced: bool,
}

impl From<&DocumentResponse> for RevisedPayload {
    fn from(response: &DocumentResponse) -> Self {
        Self {
            key: response.key.clone(),
            revision: response.revision,
            content_hash: response.content_hash.clone(),
            enforced: response.enforced,
        }
    }
}

fn refused(error: magentos_domain::versioning::Refusal) -> StorageError {
    StorageError::DocumentRefused(error.to_string())
}

/// Only preferences live at the user scope: a person's own layer chooses
/// among what they may already do and never changes what the others hold.
fn ensure_kind_at_scope(kind: DocumentKind, scope: ScopeRef) -> Result<(), StorageError> {
    if scope.scope == magentos_contracts::Scope::User && kind != DocumentKind::Preferences {
        return Err(StorageError::InvalidRequest(
            ValidationError::InvalidDocument(format!(
                "a {} document is not kept at the user scope",
                kind.as_str()
            )),
        ));
    }
    Ok(())
}

/// The shared save: checks the rules and the revision the author saw, and
/// returns the head unchanged when the document and the lock equal it.
#[expect(
    clippy::too_many_arguments,
    reason = "saves, rollbacks, and accepted proposals all pass the same parts through"
)]
pub(crate) async fn save_in(
    transaction: &mut PgConnection,
    by: &Principal,
    kind: DocumentKind,
    scope: ScopeRef,
    name: &str,
    document: &serde_json::Value,
    enforced: Option<bool>,
    expected_revision: Option<i64>,
    reason: Option<&str>,
    restored_from: Option<i64>,
) -> Result<Executed<DocumentResponse>, StorageError> {
    ensure_kind_at_scope(kind, scope)?;
    let chain = require_manage(&mut *transaction, by, scope).await?;
    lock(&mut *transaction, kind, scope, name).await?;
    let head = head_in(&mut *transaction, kind, scope, name).await?;
    if let Some(expected) = expected_revision
        && expected != head.as_ref().map_or(0, |head| head.revision)
    {
        return Err(StorageError::DocumentConflict(format!(
            "the document is at revision {}, not {expected}; read it again",
            head.map_or(0, |head| head.revision)
        )));
    }
    let enforced = enforced.unwrap_or_else(|| head.as_ref().is_some_and(|head| head.enforced));
    let layers = layers_in(&mut *transaction, kind, &chain, scope, name).await?;
    check_save(kind, &layers, document, enforced).map_err(refused)?;
    if let Some(head) = head
        && head.content_hash == content_hash(document)
        && head.enforced == enforced
    {
        return Ok(Executed {
            response: head,
            events: Vec::new(),
        });
    }
    let response = write_head(
        &mut *transaction,
        by,
        kind,
        scope,
        name,
        document,
        enforced,
        reason,
        restored_from,
    )
    .await?;
    let event = revised_event(by, &response)?;
    Ok(Executed {
        response,
        events: vec![event],
    })
}

impl Store {
    /// Saves a document as its next revision, unless it equals the latest, which
    /// is then returned as it is. The caller needs `io.magentos.document.manage`
    /// at the scope.
    pub async fn save_document(
        &self,
        by: &Principal,
        kind: DocumentKind,
        name: &str,
        request: SaveDocumentRequest,
        idempotency_key: &str,
    ) -> Result<DocumentResponse, StorageError> {
        validate_save_document(name, &request).map_err(invalid)?;
        let hash = request_hash(DOCUMENT_SAVE_SCOPE, &(kind, name, &request))?;
        let by = *by;
        let name = name.to_owned();
        self.run_command(
            DOCUMENT_SAVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                save_in(
                    transaction,
                    &by,
                    kind,
                    request.scope,
                    &name,
                    &request.document,
                    request.enforced,
                    request.expected_revision,
                    request.reason.as_deref(),
                    None,
                )
                .await
            },
        )
        .await
    }

    /// A document's head, or [`StorageError::DocumentNotFound`].
    pub async fn get_document(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
        name: &str,
    ) -> Result<DocumentResponse, StorageError> {
        validate_document_name(name).map_err(invalid)?;
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        head_in(&mut connection, kind, scope, name)
            .await?
            .ok_or(StorageError::DocumentNotFound)
    }

    /// The documents of one kind that `scope` holds, by name.
    pub async fn list_documents(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
    ) -> Result<Vec<DocumentResponse>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        let rows: Vec<HeadRow> = sqlx::query_as(&format!(
            "SELECT {HEAD_COLUMNS} FROM documents
             WHERE kind = $1 AND scope = $2 AND scope_id = $3 ORDER BY name"
        ))
        .bind(kind.as_str())
        .bind(scope.scope.as_str())
        .bind(scope.key())
        .fetch_all(&mut *connection)
        .await?;
        rows.into_iter().map(HeadRow::into_response).collect()
    }

    /// The approved layers a scope's document sits under, widest first: what
    /// consumers fold into the effective document.
    pub async fn document_layers(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
        name: &str,
    ) -> Result<Vec<DocumentResponse>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let chain = chain_in(&mut connection, scope).await?;
        let mut layers = Vec::new();
        for candidate in chain.0 {
            if let Some(head) = head_in(&mut connection, kind, candidate, name).await?
                && head.status == DocumentStatus::Approved
                && rules(kind).validate(&head.document).is_ok()
            {
                layers.push(head);
            }
        }
        Ok(layers)
    }

    /// A document's revisions, newest first, `limit` at a time, those before
    /// revision `before` when it is given.
    pub async fn list_revisions(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
        name: &str,
        before: Option<i64>,
        limit: u32,
    ) -> Result<ListRevisionsResponse, StorageError> {
        validate_document_name(name).map_err(invalid)?;
        let limit = i64::from(limit.clamp(1, MAX_REVISION_PAGE));
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        let mut rows: Vec<RevisionRow> = sqlx::query_as(&format!(
            "SELECT {REVISION_COLUMNS} FROM document_revisions
             WHERE kind = $1 AND scope = $2 AND scope_id = $3 AND name = $4
               AND revision < COALESCE($5, 9223372036854775807)
             ORDER BY revision DESC LIMIT $6"
        ))
        .bind(kind.as_str())
        .bind(scope.scope.as_str())
        .bind(scope.key())
        .bind(name)
        .bind(before)
        .bind(limit + 1)
        .fetch_all(&mut *connection)
        .await?;
        let has_more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        Ok(ListRevisionsResponse {
            revisions: rows.iter().map(RevisionRow::summary).collect(),
            has_more,
        })
    }

    /// One revision with its document.
    pub async fn get_revision(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
        name: &str,
        revision: i64,
    ) -> Result<RevisionResponse, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        revision_in(&mut connection, kind, scope, name, revision).await
    }

    /// What differs between two revisions of a document.
    pub async fn diff_revisions(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
        name: &str,
        from: i64,
        to: i64,
    ) -> Result<RevisionDiffResponse, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        let before = revision_in(&mut connection, kind, scope, name, from).await?;
        let after = revision_in(&mut connection, kind, scope, name, to).await?;
        Ok(RevisionDiffResponse {
            from,
            to,
            changes: diff(&before.document, &after.document),
        })
    }

    /// Restores a revision as a new one. The restored document is checked
    /// again against the rules and the scopes above as they stand now, so a
    /// rollback never brings back something that would be refused today.
    pub async fn rollback_document(
        &self,
        by: &Principal,
        kind: DocumentKind,
        name: &str,
        request: RollbackDocumentRequest,
        idempotency_key: &str,
    ) -> Result<DocumentResponse, StorageError> {
        validate_document_name(name).map_err(invalid)?;
        let hash = request_hash(DOCUMENT_ROLLBACK_SCOPE, &(kind, name, request))?;
        let by = *by;
        let name = name.to_owned();
        self.run_command(
            DOCUMENT_ROLLBACK_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let target = revision_in(
                    &mut *transaction,
                    kind,
                    request.scope,
                    &name,
                    request.revision,
                )
                .await?;
                let reason = format!("rolled back to revision {}", request.revision);
                save_in(
                    transaction,
                    &by,
                    kind,
                    request.scope,
                    &name,
                    &target.document,
                    None,
                    None,
                    Some(&reason),
                    Some(request.revision),
                )
                .await
            },
        )
        .await
    }

    /// Approves the latest revision, or sends it back to draft.
    pub async fn set_document_status(
        &self,
        by: &Principal,
        kind: DocumentKind,
        name: &str,
        request: SetDocumentStatusRequest,
        idempotency_key: &str,
    ) -> Result<DocumentResponse, StorageError> {
        validate_document_name(name).map_err(invalid)?;
        let hash = request_hash(DOCUMENT_STATUS_SCOPE, &(kind, name, request))?;
        let by = *by;
        let name = name.to_owned();
        self.run_command(
            DOCUMENT_STATUS_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                require_manage(&mut *transaction, &by, request.scope).await?;
                lock(&mut *transaction, kind, request.scope, &name).await?;
                let head = head_in(&mut *transaction, kind, request.scope, &name)
                    .await?
                    .ok_or(StorageError::DocumentNotFound)?;
                if head.revision != request.revision {
                    return Err(StorageError::DocumentConflict(format!(
                        "the document is at revision {}, not {}",
                        head.revision, request.revision
                    )));
                }
                if head.status == request.status {
                    return Ok(Executed {
                        response: head,
                        events: Vec::new(),
                    });
                }
                rules(kind)
                    .validate(&head.document)
                    .map_err(StorageError::DocumentRefused)?;
                let row: HeadRow = sqlx::query_as(&format!(
                    "UPDATE documents SET status = $5, updated_by = $6, updated_at = now()
                     WHERE kind = $1 AND scope = $2 AND scope_id = $3 AND name = $4
                     RETURNING {HEAD_COLUMNS}"
                ))
                .bind(kind.as_str())
                .bind(request.scope.scope.as_str())
                .bind(request.scope.key())
                .bind(&name)
                .bind(request.status.as_str())
                .bind(by.actor_id())
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response()?;
                let event = NewEvent::new(
                    "document",
                    request.scope.key(),
                    DOCUMENT_STATUS_CHANGED,
                    &Audited::new(by.acting_user(), &RevisedPayload::from(&response)),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Proposes a revision, for a person with the capability to accept or
    /// reject. The proposal is checked against the kind's rules now, so a
    /// person is never asked to accept one that could not be saved.
    pub async fn propose_document(
        &self,
        by: &Principal,
        kind: DocumentKind,
        name: &str,
        request: ProposeDocumentRequest,
        idempotency_key: &str,
    ) -> Result<ProposalResponse, StorageError> {
        validate_document_name(name).map_err(invalid)?;
        validate_document_shape(&request.document).map_err(invalid)?;
        validate_reason(request.reason.as_deref()).map_err(invalid)?;
        rules(kind)
            .validate(&request.document)
            .map_err(StorageError::DocumentRefused)?;
        let hash = request_hash(DOCUMENT_PROPOSE_SCOPE, &(kind, name, &request))?;
        let by = *by;
        let name = name.to_owned();
        self.run_command(
            DOCUMENT_PROPOSE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                chain_in(&mut *transaction, request.scope).await?;
                let base = head_in(&mut *transaction, kind, request.scope, &name)
                    .await?
                    .map_or(0, |head| head.revision);
                let row: ProposalRow = sqlx::query_as(&format!(
                    "INSERT INTO document_proposals
                        (id, kind, scope, scope_id, name, base_revision, document, reason,
                         proposed_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                     RETURNING {PROPOSAL_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(kind.as_str())
                .bind(request.scope.scope.as_str())
                .bind(request.scope.key())
                .bind(&name)
                .bind(base)
                .bind(Json(&request.document))
                .bind(request.reason.as_deref())
                .bind(by.actor_id())
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response()?;
                let event = NewEvent::new(
                    "document",
                    request.scope.key(),
                    DOCUMENT_PROPOSED,
                    &Audited::new(by.acting_user(), &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The open proposals for a scope's documents of one kind.
    pub async fn list_proposals(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
    ) -> Result<Vec<ProposalResponse>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        chain_in(&mut connection, scope).await?;
        let rows: Vec<ProposalRow> = sqlx::query_as(&format!(
            "SELECT {PROPOSAL_COLUMNS} FROM document_proposals
             WHERE kind = $1 AND scope = $2 AND scope_id = $3 AND status = 'open'
             ORDER BY created_at"
        ))
        .bind(kind.as_str())
        .bind(scope.scope.as_str())
        .bind(scope.key())
        .fetch_all(&mut *connection)
        .await?;
        rows.into_iter().map(ProposalRow::into_response).collect()
    }

    /// Accepts a proposal as the next revision, or rejects it. An accepted
    /// proposal written against an older revision is refused, so a person
    /// never accepts over changes they have not seen.
    pub async fn answer_proposal(
        &self,
        by: &Principal,
        id: Uuid,
        request: AnswerProposalRequest,
        idempotency_key: &str,
    ) -> Result<ProposalResponse, StorageError> {
        let hash = request_hash(DOCUMENT_ANSWER_SCOPE, &(id, request))?;
        let by = *by;
        self.run_command(
            DOCUMENT_ANSWER_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row: ProposalRow = sqlx::query_as(&format!(
                    "SELECT {PROPOSAL_COLUMNS} FROM document_proposals WHERE id = $1 FOR UPDATE"
                ))
                .bind(id)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::DocumentNotFound)?;
                let proposal = row.into_response()?;
                require_manage(&mut *transaction, &by, proposal.key.scope).await?;
                if proposal.status != DocumentProposalStatus::Open {
                    return Err(StorageError::DocumentConflict(
                        "the proposal was already answered".to_owned(),
                    ));
                }
                let mut accepted = None;
                if request.accept {
                    let saved = save_in(
                        &mut *transaction,
                        &by,
                        proposal.key.kind,
                        proposal.key.scope,
                        &proposal.key.name,
                        &proposal.document,
                        None,
                        Some(proposal.base_revision),
                        proposal.reason.as_deref(),
                        None,
                    )
                    .await?;
                    accepted = Some(saved.response.revision);
                }
                let row: ProposalRow = sqlx::query_as(&format!(
                    "UPDATE document_proposals
                     SET status = $2, accepted_revision = $3, decided_by = $4, decided_at = now()
                     WHERE id = $1 RETURNING {PROPOSAL_COLUMNS}"
                ))
                .bind(id)
                .bind(if request.accept {
                    "accepted"
                } else {
                    "rejected"
                })
                .bind(accepted)
                .bind(by.actor_id())
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response()?;
                let event = NewEvent::new(
                    "document",
                    response.key.scope.key(),
                    DOCUMENT_PROPOSAL_ANSWERED,
                    &Audited::new(by.acting_user(), &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }
}

async fn revision_in(
    connection: &mut PgConnection,
    kind: DocumentKind,
    scope: ScopeRef,
    name: &str,
    revision: i64,
) -> Result<RevisionResponse, StorageError> {
    let row: RevisionRow = sqlx::query_as(&format!(
        "SELECT {REVISION_COLUMNS} FROM document_revisions
         WHERE kind = $1 AND scope = $2 AND scope_id = $3 AND name = $4 AND revision = $5"
    ))
    .bind(kind.as_str())
    .bind(scope.scope.as_str())
    .bind(scope.key())
    .bind(name)
    .bind(revision)
    .fetch_optional(connection)
    .await?
    .ok_or(StorageError::DocumentNotFound)?;
    Ok(RevisionResponse {
        summary: row.summary(),
        document: row.document.0,
    })
}
