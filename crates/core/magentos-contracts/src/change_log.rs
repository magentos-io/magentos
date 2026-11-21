//! Read contracts for the change log, the book of every row modification.

use std::{collections::BTreeMap, fmt, str::FromStr};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{ActorKind, ValidationError};

/// SSE event type of one committed transaction on the change log stream.
pub const CHANGE_LOG_COMMITTED_EVENT: &str = "io.magentos.change_log.committed.v1";

/// PostgreSQL notification channel that announces each new commit position.
pub const CHANGE_LOG_CHANNEL: &str = "io.magentos.change_log";

/// Position of an entry in the change log. Later changes have larger IDs.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeLogEntryId(pub i64);

/// What a change did to its row.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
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
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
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
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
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
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeLogPage {
    /// Matching entries.
    pub entries: Vec<ChangeLogEntry>,
    /// Pass as `before` to read the next page; absent on the last page.
    pub next_before: Option<ChangeLogEntryId>,
}

/// Place of a committed transaction in the change log stream.
///
/// Positions follow commit order, so a reader that resumes after one never
/// misses a later commit. Some positions are never used. Zero is the position
/// before every commit.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeLogPosition(pub i64);

impl ChangeLogPosition {
    /// The position before every commit: reading after it replays the whole log.
    pub const START: Self = Self(0);
}

impl fmt::Display for ChangeLogPosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Parses a position a client sends back, such as an SSE `Last-Event-ID`.
impl FromStr for ChangeLogPosition {
    type Err = ValidationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let position = value
            .trim()
            .parse()
            .map(Self)
            .map_err(|_| ValidationError::InvalidChangeLogPosition)?;
        validate_change_log_position(position)?;
        Ok(position)
    }
}

/// Verifies that a position is one the server could have issued, or zero.
pub fn validate_change_log_position(position: ChangeLogPosition) -> Result<(), ValidationError> {
    if position.0 < 0 {
        return Err(ValidationError::InvalidChangeLogPosition);
    }

    Ok(())
}

/// The change log entries of one committed transaction, as streamed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeLogCommit {
    /// Place of this commit in the stream; resume after it to continue.
    pub position: ChangeLogPosition,
    /// Database transaction whose entries these are.
    pub transaction_id: i64,
    /// When the transaction committed.
    pub committed_at: DateTime<Utc>,
    /// The transaction's entries that match the stream's filters, oldest first.
    pub entries: Vec<ChangeLogEntry>,
}

/// Filters and resume point for streaming the change log.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ChangeLogStreamQuery {
    /// Stream the commits after this position. Without it, and without an SSE
    /// `Last-Event-ID`, the stream starts with the next commit.
    pub after: Option<ChangeLogPosition>,
    /// Restrict to changes filed under one resource.
    pub resource: Option<Uuid>,
    /// Restrict to changes of one table.
    pub table: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{ChangeLogPosition, ValidationError, validate_change_log_position};

    #[test]
    fn positions_parse_from_non_negative_integers() {
        assert_eq!("42".parse(), Ok(ChangeLogPosition(42)));
        assert_eq!(" 0 ".parse(), Ok(ChangeLogPosition::START));
        for invalid in ["", "-1", "1.5", "abc", "99999999999999999999"] {
            assert_eq!(
                invalid.parse::<ChangeLogPosition>(),
                Err(ValidationError::InvalidChangeLogPosition),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn negative_positions_are_invalid() {
        assert!(validate_change_log_position(ChangeLogPosition::START).is_ok());
        assert_eq!(
            validate_change_log_position(ChangeLogPosition(-1)),
            Err(ValidationError::InvalidChangeLogPosition)
        );
    }

    #[test]
    fn positions_display_as_their_number() {
        assert_eq!(ChangeLogPosition(7).to_string(), "7");
    }
}
