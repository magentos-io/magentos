//! Versioned documents: one mechanism for every setting that people edit at
//! runtime and that needs a history.
//!
//! A document has a kind, a scope, and a name. Every save that changes it is a
//! numbered revision, a rollback restores an old revision as a new one, and
//! whatever uses a document records the revision it used. The duty matrix,
//! flows, limits, blueprints, and feature briefs are documents; each kind
//! brings its own validation and its own rule for how a scope may narrow the
//! scopes above it (see `magentos_domain::versioning`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ScopeRef, ValidationError};

/// The largest document, in bytes of its JSON.
pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// The longest document name.
pub const MAX_DOCUMENT_NAME_LENGTH: usize = 64;
/// The longest reason that goes with a revision.
pub const MAX_REVISION_REASON_LENGTH: usize = 500;
/// Most revisions one listing returns.
pub const MAX_REVISION_PAGE: u32 = 200;

/// Event queued when a document gets a revision, by a save, a rollback, or an
/// accepted proposal.
pub const DOCUMENT_REVISED: &str = "io.magentos.document.revised.v1";
/// Event queued when a document's status changes.
pub const DOCUMENT_STATUS_CHANGED: &str = "io.magentos.document.status_changed.v1";
/// Event queued when someone proposes a revision.
pub const DOCUMENT_PROPOSED: &str = "io.magentos.document.proposed.v1";
/// Event queued when a proposal is answered.
pub const DOCUMENT_PROPOSAL_ANSWERED: &str = "io.magentos.document.proposal_answered.v1";

/// What a document is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum DocumentKind {
    /// What each duty may do and claim.
    DutyMatrix,
    /// The steps a task goes through.
    Flow,
    /// What one attempt does: the modules it runs, in order, and the gates
    /// and caps around them.
    Loop,
    /// Caps on splitting, thresholds, and what agents decide on their own.
    Limits,
    /// A catalog entry: a flow, a duty set, or a limits preset.
    Blueprint,
    /// A feature being shaped before it becomes tasks.
    FeatureBrief,
    /// One person's defaults: the flow to start with, the repository to work
    /// in, what to be told about. They grant and limit nothing.
    Preferences,
}

impl DocumentKind {
    /// Every kind.
    pub const ALL: [Self; 7] = [
        Self::DutyMatrix,
        Self::Flow,
        Self::Loop,
        Self::Limits,
        Self::Blueprint,
        Self::FeatureBrief,
        Self::Preferences,
    ];

    /// Its name in the database and in routes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DutyMatrix => "duty_matrix",
            Self::Flow => "flow",
            Self::Loop => "loop",
            Self::Limits => "limits",
            Self::Blueprint => "blueprint",
            Self::FeatureBrief => "feature_brief",
            Self::Preferences => "preferences",
        }
    }

    /// Parses the stored or routed name.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    /// Whether a scope's value of this kind can be locked against the scopes
    /// below it. Briefs are working drafts and preferences are a person's own;
    /// neither is ever locked.
    pub const fn can_be_enforced(self) -> bool {
        !matches!(self, Self::FeatureBrief | Self::Preferences)
    }

    /// Whether a saved revision waits for a person to approve it. A person's
    /// own preferences do not: no one else's say is needed.
    pub const fn needs_approval(self) -> bool {
        !matches!(self, Self::Preferences)
    }
}

impl std::str::FromStr for DocumentKind {
    type Err = ValidationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
            .ok_or_else(|| ValidationError::InvalidDocument(format!("unknown kind `{value}`")))
    }
}

/// `PUT /v1/me/preferences`: saves the caller's own preferences.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SavePreferencesRequest {
    /// The preferences, as the `preferences` kind describes them.
    #[cfg_attr(test, ts(type = "import('./serde_json/JsonValue').JsonValue"))]
    pub document: serde_json::Value,
    /// The revision the caller saw, or 0 for none; refused when another was
    /// saved since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<i64>,
}

/// The name a person's preferences are kept under.
pub const PREFERENCES_NAME: &str = "default";

/// Whether a document may be used.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum DocumentStatus {
    /// Written and not yet approved: consumers ignore it.
    #[default]
    Draft,
    /// A person with the capability approved this revision.
    Approved,
}

impl DocumentStatus {
    /// Its name in the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "draft" => Some(Self::Draft),
            "approved" => Some(Self::Approved),
            _ => None,
        }
    }
}

/// Which document: a kind, a scope, and a name. The name is `default` for
/// the kinds that have one document per scope.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DocumentKey {
    /// What it is.
    pub kind: DocumentKind,
    /// Where it applies.
    pub scope: ScopeRef,
    /// Its name within the kind and scope.
    pub name: String,
}

/// The name of the one document a scope has, for kinds that have only one.
pub const DEFAULT_DOCUMENT_NAME: &str = "default";

/// The loop an attempt runs, pinned when the task is claimed: editing the
/// document afterwards never changes an attempt in flight.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LoopPin {
    /// The loop's name.
    pub name: String,
    /// The scope whose document applied (`tenant`, `project`, ...), or `None`
    /// for a built-in loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The revision of that document; 0 for a built-in loop.
    pub revision: i64,
    /// The loop as it was then.
    #[cfg_attr(test, ts(type = "import('./serde_json/JsonValue').JsonValue"))]
    pub document: serde_json::Value,
    /// Why this loop and not another, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

/// A document as it stands now.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DocumentResponse {
    /// Which document.
    pub key: DocumentKey,
    /// The number of its latest revision; 0 when it has none yet.
    pub revision: i64,
    /// Whether it may be used.
    pub status: DocumentStatus,
    /// Whether the scopes below may not change it.
    pub enforced: bool,
    /// The hash of its canonical JSON, equal for equal documents.
    pub content_hash: String,
    /// The document itself.
    pub document: serde_json::Value,
    /// Who made the latest revision.
    pub updated_by: Option<Uuid>,
    /// When.
    pub updated_at: Option<DateTime<Utc>>,
}

/// A revision in a listing.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RevisionSummary {
    /// Its number.
    pub revision: i64,
    /// Its status when it was made.
    pub status: DocumentStatus,
    /// The hash of its canonical JSON.
    pub content_hash: String,
    /// Who made it.
    pub author: Option<Uuid>,
    /// Why, in the author's words.
    pub reason: Option<String>,
    /// The revision it restores, when it came from a rollback.
    pub restored_from: Option<i64>,
    /// When.
    pub created_at: DateTime<Utc>,
}

/// `GET /v1/documents/{kind}/{name}/revisions`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListRevisionsResponse {
    /// Newest first.
    pub revisions: Vec<RevisionSummary>,
    /// Whether older revisions exist.
    pub has_more: bool,
}

/// One revision with its document.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RevisionResponse {
    /// What the listing shows.
    #[serde(flatten)]
    pub summary: RevisionSummary,
    /// The document at this revision.
    pub document: serde_json::Value,
}

/// One difference between two revisions: a JSON path, and what stood there.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RevisionChange {
    /// A JSON pointer, `/steps/1/role`.
    pub path: String,
    /// The value before; absent when it was added.
    pub before: Option<serde_json::Value>,
    /// The value after; absent when it was removed.
    pub after: Option<serde_json::Value>,
}

/// `GET .../diff?from=&to=`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RevisionDiffResponse {
    /// The older revision.
    pub from: i64,
    /// The newer revision.
    pub to: i64,
    /// What differs, in path order.
    pub changes: Vec<RevisionChange>,
}

/// `PUT /v1/documents/{kind}/{name}`: saves a document as a new revision,
/// unless it equals the latest.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SaveDocumentRequest {
    /// The scope, absent for the whole deployment.
    pub scope: ScopeRef,
    /// The document.
    pub document: serde_json::Value,
    /// The revision the author saw; a save over a newer one is refused, so
    /// two people never overwrite each other unseen. Absent to skip the check
    /// when creating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<i64>,
    /// Lock the document against the scopes below. Absent keeps the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforced: Option<bool>,
    /// Why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST .../rollback`: restores a revision as a new revision.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RollbackDocumentRequest {
    /// The scope, absent for the whole deployment.
    pub scope: ScopeRef,
    /// The revision to return to.
    pub revision: i64,
}

/// `POST .../status`: approves the latest revision, or sends it back to draft.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SetDocumentStatusRequest {
    /// The scope, absent for the whole deployment.
    pub scope: ScopeRef,
    /// The new status.
    pub status: DocumentStatus,
    /// The revision being approved, so approval never lands on a newer one.
    pub revision: i64,
}

/// Where a proposal stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum DocumentProposalStatus {
    /// Waiting for a person.
    Open,
    /// A person accepted it and it became a revision.
    Accepted,
    /// A person turned it down.
    Rejected,
}

impl DocumentProposalStatus {
    /// Its name in the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "accepted" => Some(Self::Accepted),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// A revision somebody proposes and a person answers. Agents never write a
/// document; they propose.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProposalResponse {
    /// Its id.
    pub id: Uuid,
    /// Which document.
    pub key: DocumentKey,
    /// The revision it was written against.
    pub base_revision: i64,
    /// The document it proposes.
    pub document: serde_json::Value,
    /// Why.
    pub reason: Option<String>,
    /// Who proposed it.
    pub proposed_by: Option<Uuid>,
    /// Where it stands.
    pub status: DocumentProposalStatus,
    /// The revision an accepted proposal became.
    pub accepted_revision: Option<i64>,
    /// When it was proposed.
    pub created_at: DateTime<Utc>,
}

/// `POST /v1/documents/{kind}/{name}/proposals`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProposeDocumentRequest {
    /// The scope, absent for the whole deployment.
    pub scope: ScopeRef,
    /// The proposed document.
    pub document: serde_json::Value,
    /// Why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST /v1/documents/proposals/{id}/answer`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AnswerProposalRequest {
    /// Accept it as a new revision, or turn it down.
    pub accept: bool,
}

/// A blueprint: a document of some kind a deployment starts from, listed by
/// `GET /v1/blueprints`. Installing one is saving its document at a scope.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BlueprintResponse {
    /// Its name, the document name it installs as.
    pub name: String,
    /// The kind of document it is.
    pub kind: DocumentKind,
    /// What it is for.
    pub description: String,
    /// The name of the document it installs as: a flow keeps its own name,
    /// and the kinds a scope has one of (the duty matrix, the limits) install
    /// as `default`, the one consumers read.
    pub install_as: String,
    /// The document.
    pub document: serde_json::Value,
}

/// `GET /v1/blueprints`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListBlueprintsResponse {
    /// The catalog.
    pub blueprints: Vec<BlueprintResponse>,
}

/// Verifies a document name: lower-case words joined by `-`, `_` or `.`.
pub fn validate_document_name(name: &str) -> Result<(), ValidationError> {
    let bad = |message: &str| Err(ValidationError::InvalidDocument(message.to_owned()));
    if name.is_empty() || name.len() > MAX_DOCUMENT_NAME_LENGTH {
        return bad("a document name has 1 to 64 characters");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    {
        return bad("a document name holds lower-case letters, digits, `-`, `_` and `.`");
    }
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return bad("a document name starts with a letter or a digit");
    }
    Ok(())
}

/// Verifies a reason.
pub fn validate_reason(reason: Option<&str>) -> Result<(), ValidationError> {
    match reason {
        Some(text) if text.chars().count() > MAX_REVISION_REASON_LENGTH => Err(
            ValidationError::InvalidDocument("a reason has at most 500 characters".to_owned()),
        ),
        Some(text) if text.chars().any(char::is_control) => Err(ValidationError::InvalidDocument(
            "a reason holds no control characters".to_owned(),
        )),
        _ => Ok(()),
    }
}

/// Verifies what any save carries, whatever the kind: a JSON object that is
/// not too large. The kind's own rules come after, in the domain.
pub fn validate_document_shape(document: &serde_json::Value) -> Result<(), ValidationError> {
    if !document.is_object() {
        return Err(ValidationError::InvalidDocument(
            "a document is a JSON object".to_owned(),
        ));
    }
    let size = serde_json::to_vec(document).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_DOCUMENT_BYTES {
        return Err(ValidationError::InvalidDocument(format!(
            "a document has at most {MAX_DOCUMENT_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Verifies a save request.
pub fn validate_save_document(
    name: &str,
    request: &SaveDocumentRequest,
) -> Result<(), ValidationError> {
    validate_document_name(name)?;
    validate_document_shape(&request.document)?;
    validate_reason(request.reason.as_deref())?;
    if request
        .expected_revision
        .is_some_and(|revision| revision < 0)
    {
        return Err(ValidationError::InvalidDocument(
            "the expected revision is not negative".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_their_names() {
        for kind in DocumentKind::ALL {
            assert_eq!(DocumentKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(DocumentKind::parse("nope"), None);
    }

    #[test]
    fn names_are_plain_words() {
        assert!(validate_document_name("default").is_ok());
        assert!(validate_document_name("plan-build.v2_x").is_ok());
        assert!(validate_document_name("").is_err());
        assert!(validate_document_name("Upper").is_err());
        assert!(validate_document_name("-lead").is_err());
        assert!(validate_document_name(&"a".repeat(65)).is_err());
    }

    #[test]
    fn a_document_is_a_bounded_object() {
        assert!(validate_document_shape(&serde_json::json!({"a": 1})).is_ok());
        assert!(validate_document_shape(&serde_json::json!([1])).is_err());
        let big = serde_json::json!({"x": "a".repeat(MAX_DOCUMENT_BYTES)});
        assert!(validate_document_shape(&big).is_err());
    }

    #[test]
    fn briefs_cannot_be_locked() {
        assert!(!DocumentKind::FeatureBrief.can_be_enforced());
        assert!(DocumentKind::Limits.can_be_enforced());
    }
}
