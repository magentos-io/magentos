//! Read contracts for the change log, the book of every row modification.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::ActorKind;

/// Position of an entry in the change log. Later changes have larger IDs.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ChangeLogEntryId(pub i64);

/// What a change did to its row.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    /// The row was created.
    Insert,
    /// The row was modified.
    Update,
    /// The row was removed.
    Delete,
}

impl ChangeKind {
    /// Returns the name stored in the change log.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// One field's value on either side of a change. Absent values are JSON null.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FieldChange {
    /// Value before the change.
    pub before: Value,
    /// Value after the change.
    pub after: Value,
}

/// One recorded row modification.
///
/// `before`, `after`, and `delta` never contain secret material: the database
/// strips it before the entry is written.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ChangeLogEntry {
    /// Position in the change log.
    pub id: ChangeLogEntryId,
    /// When the row changed.
    pub occurred_at: DateTime<Utc>,
    /// Database transaction, shared by every change committed together.
    pub transaction_id: i64,
    /// Table of the changed row.
    pub table: String,
    /// Identity of the changed row inside its table.
    pub record_key: String,
    /// What happened to the row.
    pub change: ChangeKind,
    /// Resources this change is filed under: the row and those it references.
    pub resources: Vec<Uuid>,
    /// Kind of caller that made the change; absent for manual SQL and for
    /// changes recorded before authentication existed.
    pub actor_kind: Option<ActorKind>,
    /// The agent that made the change, or the user an operator said they act
    /// as. Absent for the worker and for manual SQL.
    pub actor: Option<Uuid>,
    /// Request that caused the change, absent outside the API.
    pub request_id: Option<String>,
    /// Command that caused the change, absent for manual SQL.
    pub operation: Option<String>,
    /// Row state before the change, absent for inserts.
    pub before: Option<Value>,
    /// Row state after the change, absent for deletes.
    pub after: Option<Value>,
    /// The fields that differ between `before` and `after`.
    pub delta: BTreeMap<String, FieldChange>,
}

/// Filters for reading the change log. Results are newest first.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ChangeLogQuery {
    /// Restrict to changes of one table.
    pub table: Option<String>,
    /// Restrict to one kind of change.
    pub change: Option<ChangeKind>,
    /// Restrict to changes caused by one command, such as `tasks.claim`.
    pub operation: Option<String>,
    /// Restrict to changes by one actor: an agent or an operator's user label.
    pub actor: Option<Uuid>,
    /// Restrict to changes by one kind of caller.
    pub actor_kind: Option<ActorKind>,
    /// Restrict to changes caused by one request.
    pub request_id: Option<String>,
    /// Restrict to changes at or after this time.
    pub since: Option<DateTime<Utc>>,
    /// Restrict to changes before this time.
    pub until: Option<DateTime<Utc>>,
    /// Continue from a previous page's `next_before`.
    pub before: Option<ChangeLogEntryId>,
    /// Maximum number of entries to return.
    pub limit: Option<u32>,
}

/// One page of change log entries, newest first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ChangeLogPage {
    /// Matching entries.
    pub entries: Vec<ChangeLogEntry>,
    /// Pass as `before` to read the next page; absent on the last page.
    pub next_before: Option<ChangeLogEntryId>,
}
