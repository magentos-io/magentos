//! Issues Magentos opened in a tracker, recorded so that a repeated request
//! returns the same issue instead of opening another.

use magentos_contracts::{
    ConnectionId, CreateTrackerIssueRequest, TrackerIssue, UserId, validate_create_tracker_issue,
};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
};

const ISSUE_CREATE_SCOPE: &str = "connections.create_issue";

impl Store {
    /// The issue a [`Self::record_tracker_issue`] already recorded under this
    /// key, so the caller does not open it again.
    pub async fn stored_tracker_issue(
        &self,
        connection_id: ConnectionId,
        request: &CreateTrackerIssueRequest,
        idempotency_key: &str,
    ) -> Result<Option<TrackerIssue>, StorageError> {
        let hash = request_hash(ISSUE_CREATE_SCOPE, &(connection_id, request))?;
        self.stored_response(ISSUE_CREATE_SCOPE, idempotency_key, &hash)
            .await
    }

    /// Records that the caller opened `issue` through `connection_id`.
    ///
    /// The caller opens it first, outside any transaction. A repeat with the
    /// same key and request returns the first issue; two first attempts racing
    /// on one key may both open one, and only the first is recorded.
    pub async fn record_tracker_issue(
        &self,
        connection_id: ConnectionId,
        request: &CreateTrackerIssueRequest,
        issue: TrackerIssue,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TrackerIssue, StorageError> {
        validate_create_tracker_issue(request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(ISSUE_CREATE_SCOPE, &(connection_id, request))?;
        self.run_command(
            ISSUE_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                // Holds the aggregate for its event sequence.
                let exists: Option<Uuid> =
                    sqlx::query_scalar("SELECT id FROM connections WHERE id = $1 FOR UPDATE")
                        .bind(connection_id.0)
                        .fetch_optional(&mut **transaction)
                        .await?;
                exists.ok_or(StorageError::ConnectionNotFound)?;
                let event = NewEvent::new(
                    "connection",
                    connection_id.0,
                    "io.magentos.connection.issue_created.v1",
                    &Audited::new(actor, &issue),
                )?;
                Ok(Executed {
                    response: issue,
                    events: vec![event],
                })
            },
        )
        .await
    }
}
