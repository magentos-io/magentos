//! Attribution, reads, and the live stream of the change log.
//!
//! Database triggers write the log, so a mutation cannot skip it. This module
//! tells those triggers who is acting: open every writing transaction with
//! [`Store::begin_change`], or its changes are recorded without attribution.
//!
//! Each transaction that writes the log also takes a commit position as it
//! commits (migration 0017). Positions follow commit order, which makes them
//! a cursor for following the log live: see [`Store::read_commits`].

use std::{collections::HashMap, future::Future};

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ActorKind, CHANGE_LOG_CHANNEL, ChangeKind, ChangeLogCommit, ChangeLogEntry, ChangeLogEntryId,
    ChangeLogPage, ChangeLogPosition, ChangeLogQuery, ChangeLogStreamQuery, Principal,
};
use magentos_domain::field_delta;
use serde_json::Value;
use sqlx::{
    FromRow, PgPool, Postgres, Transaction,
    postgres::{PgListener, PgPoolOptions},
    types::Json,
};
use uuid::Uuid;

use crate::{StorageError, Store, list_limit};

const ENTRY_COLUMNS: &str = "id, occurred_at, transaction_id, table_name, record_key, change_kind,
    resources, actor_kind, actor, request_id, operation, before_state, after_state";

/// Who caused the mutations of the current request.
#[derive(Clone, Debug, Default)]
pub struct ChangeContext {
    /// The authenticated caller. `None` outside the API, for example in tests
    /// and maintenance code, whose changes are recorded without an actor.
    pub principal: Option<Principal>,
    /// Request identifier shared with the transport's logs.
    pub request_id: Option<String>,
}

tokio::task_local! {
    static CHANGE_CONTEXT: ChangeContext;
}

/// Attributes every mutation `future` performs to `context`.
///
/// The context follows the current task only, so work moved to a spawned task
/// must enter its own scope.
pub async fn with_change_context<F: Future>(context: ChangeContext, future: F) -> F::Output {
    CHANGE_CONTEXT.scope(context, future).await
}

/// Returns the principal of the current change context, if any.
pub(crate) fn current_principal() -> Option<Principal> {
    CHANGE_CONTEXT
        .try_with(|context| context.principal)
        .ok()
        .flatten()
}

impl Store {
    /// Opens a transaction whose changes are attributed to `operation` and the
    /// current [`ChangeContext`].
    pub(crate) async fn begin_change(
        &self,
        operation: &str,
    ) -> Result<Transaction<'static, Postgres>, StorageError> {
        let context = CHANGE_CONTEXT
            .try_with(ChangeContext::clone)
            .unwrap_or_default();
        #[expect(
            clippy::disallowed_methods,
            reason = "the one place a writing transaction is opened"
        )]
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "SELECT set_config('magentos.actor', $1, TRUE),
                    set_config('magentos.request_id', $2, TRUE),
                    set_config('magentos.operation', $3, TRUE),
                    set_config('magentos.actor_kind', $4, TRUE)",
        )
        .bind(
            context
                .principal
                .and_then(|principal| principal.actor_id())
                .map_or_else(String::new, |id| id.to_string()),
        )
        .bind(context.request_id.unwrap_or_default())
        .bind(operation)
        .bind(
            context
                .principal
                .map_or("", |principal| principal.actor_kind().as_str()),
        )
        .execute(&mut *transaction)
        .await?;
        Ok(transaction)
    }

    /// Opens a read-only transaction, for reads that take several queries.
    ///
    /// PostgreSQL refuses any write inside it, so a read cannot turn into a
    /// mutation the change log would record without attribution. Writes open
    /// their transaction with [`Store::begin_change`].
    pub(crate) async fn begin_read(&self) -> Result<Transaction<'static, Postgres>, StorageError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the one place a read-only transaction is opened"
        )]
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *transaction)
            .await?;
        Ok(transaction)
    }

    /// Reads the change log, newest first.
    pub async fn list_changes(
        &self,
        query: &ChangeLogQuery,
    ) -> Result<ChangeLogPage, StorageError> {
        self.read_changes("$1::uuid IS NULL", None, query).await
    }

    /// Reads the changes filed under one resource, newest first.
    ///
    /// The history outlives the resource, so an unknown ID is an empty page
    /// rather than an error.
    pub async fn list_resource_changes(
        &self,
        resource_id: Uuid,
        query: &ChangeLogQuery,
    ) -> Result<ChangeLogPage, StorageError> {
        self.read_changes("resources @> ARRAY[$1::uuid]", Some(resource_id), query)
            .await
    }

    /// Returns one change log entry.
    pub async fn get_change(&self, id: ChangeLogEntryId) -> Result<ChangeLogEntry, StorageError> {
        let row = sqlx::query_as::<_, ChangeRow>(&format!(
            "SELECT {ENTRY_COLUMNS} FROM change_log WHERE id = $1"
        ))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::ChangeLogEntryNotFound)?;
        row.try_into()
    }

    /// Runs a page query. `resource_filter` is a fixed predicate on `$1`, kept
    /// out of the shared SQL so that resource reads can use the GIN index.
    async fn read_changes(
        &self,
        resource_filter: &str,
        resource_id: Option<Uuid>,
        query: &ChangeLogQuery,
    ) -> Result<ChangeLogPage, StorageError> {
        let limit = list_limit(query.limit) as usize;
        let rows = sqlx::query_as::<_, ChangeRow>(&format!(
            "SELECT {ENTRY_COLUMNS} FROM change_log
             WHERE {resource_filter}
               AND ($2::text IS NULL OR table_name = $2)
               AND ($3::text IS NULL OR change_kind = $3)
               AND ($4::text IS NULL OR operation = $4)
               AND ($5::uuid IS NULL OR actor = $5)
               AND ($6::text IS NULL OR request_id = $6)
               AND ($7::timestamptz IS NULL OR occurred_at >= $7)
               AND ($8::timestamptz IS NULL OR occurred_at < $8)
               AND ($9::bigint IS NULL OR id < $9)
               AND ($11::text IS NULL OR actor_kind = $11)
             ORDER BY id DESC
             LIMIT $10"
        ))
        .bind(resource_id)
        .bind(query.table.as_deref())
        .bind(query.change.map(ChangeKind::as_str))
        .bind(query.operation.as_deref())
        .bind(query.actor)
        .bind(query.request_id.as_deref())
        .bind(query.since)
        .bind(query.until)
        .bind(query.before.map(|id| id.0))
        .bind(limit as i64 + 1)
        .bind(query.actor_kind.map(ActorKind::as_str))
        .fetch_all(&self.pool)
        .await?;

        let has_more = rows.len() > limit;
        let entries = rows
            .into_iter()
            .take(limit)
            .map(ChangeLogEntry::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let next_before = has_more
            .then(|| entries.last().map(|entry| entry.id))
            .flatten();
        Ok(ChangeLogPage {
            entries,
            next_before,
        })
    }
}

/// Commits read from the change log stream.
#[derive(Debug)]
pub struct CommitBatch {
    /// Commits with at least one entry that matches the filters, in commit order.
    pub commits: Vec<ChangeLogCommit>,
    /// Last position read, whether or not its commit matched; read after it
    /// next. Absent when no commit follows the requested position.
    pub scanned_to: Option<ChangeLogPosition>,
}

impl Store {
    /// Returns the position of the latest commit, or [`ChangeLogPosition::START`]
    /// before the first one.
    pub async fn change_log_head(&self) -> Result<ChangeLogPosition, StorageError> {
        let position: i64 =
            sqlx::query_scalar("SELECT COALESCE(max(position), 0) FROM change_log_commits")
                .fetch_one(&self.pool)
                .await?;
        Ok(ChangeLogPosition(position))
    }

    /// Reads up to `limit` commits after `after`, in commit order, with their
    /// entries that match `query`. `query.after` is ignored: `after` is the
    /// reader's own cursor.
    ///
    /// No commit can later appear before the last one returned, so a reader
    /// that continues after [`CommitBatch::scanned_to`] misses nothing.
    pub async fn read_commits(
        &self,
        after: ChangeLogPosition,
        query: &ChangeLogStreamQuery,
        limit: u32,
    ) -> Result<CommitBatch, StorageError> {
        let commits = sqlx::query_as::<_, (i64, i64, DateTime<Utc>)>(
            "SELECT position, transaction_id, committed_at FROM change_log_commits
             WHERE position > $1
             ORDER BY position
             LIMIT $2",
        )
        .bind(after.0)
        .bind(i64::from(limit.max(1)))
        .fetch_all(&self.pool)
        .await?;
        let Some(&(last_position, _, _)) = commits.last() else {
            return Ok(CommitBatch {
                commits: Vec::new(),
                scanned_to: None,
            });
        };

        // The commit rows above are committed, so their entries are visible.
        let transaction_ids: Vec<i64> = commits.iter().map(|commit| commit.1).collect();
        let rows = sqlx::query_as::<_, ChangeRow>(&format!(
            "SELECT {ENTRY_COLUMNS} FROM change_log
             WHERE transaction_id = ANY($1)
               AND ($2::uuid IS NULL OR resources @> ARRAY[$2::uuid])
               AND ($3::text IS NULL OR table_name = $3)
             ORDER BY id"
        ))
        .bind(&transaction_ids)
        .bind(query.resource)
        .bind(query.table.as_deref())
        .fetch_all(&self.pool)
        .await?;

        let mut entries: HashMap<i64, Vec<ChangeLogEntry>> = HashMap::new();
        for row in rows {
            let entry = ChangeLogEntry::try_from(row)?;
            entries.entry(entry.transaction_id).or_default().push(entry);
        }
        let commits = commits
            .into_iter()
            .filter_map(|(position, transaction_id, committed_at)| {
                entries
                    .remove(&transaction_id)
                    .map(|entries| ChangeLogCommit {
                        position: ChangeLogPosition(position),
                        transaction_id,
                        committed_at,
                        entries,
                    })
            })
            .collect();
        Ok(CommitBatch {
            commits,
            scanned_to: Some(ChangeLogPosition(last_position)),
        })
    }

    /// Listens for new commits on a connection of its own.
    ///
    /// The listener holds its connection for as long as it lives, so it does
    /// not take one from the store's pool. It stops when that pool is closed.
    pub async fn listen_for_commits(&self) -> Result<CommitListener, StorageError> {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with(self.pool.connect_options().as_ref().clone());
        let mut listener = PgListener::connect_with(&pool).await?;
        listener.listen(CHANGE_LOG_CHANNEL).await?;
        Ok(CommitListener {
            listener,
            store: self.pool.clone(),
        })
    }
}

/// Announcements of new commits, received after each commit is visible.
pub struct CommitListener {
    listener: PgListener,
    /// Pool of the store that opened the listener, which outlives it.
    store: PgPool,
}

impl CommitListener {
    /// Waits for the next commit and returns its position.
    ///
    /// Returns `None` when the connection was lost: commits made meanwhile were
    /// not announced, so read the log again. The next call reconnects. Fails
    /// once the store's pool is closed; drop the listener to close its
    /// connection too.
    pub async fn next(&mut self) -> Result<Option<ChangeLogPosition>, StorageError> {
        loop {
            let received = tokio::select! {
                received = self.listener.try_recv() => received?,
                () = self.store.close_event() => return Err(sqlx::Error::PoolClosed.into()),
            };
            let Some(notification) = received else {
                return Ok(None);
            };
            // Anything else sent on the channel is not a commit; skip it.
            if let Ok(position) = notification.payload().parse() {
                return Ok(Some(position));
            }
        }
    }
}

#[derive(FromRow)]
struct ChangeRow {
    id: i64,
    occurred_at: DateTime<Utc>,
    transaction_id: i64,
    table_name: String,
    record_key: String,
    change_kind: String,
    resources: Vec<Uuid>,
    actor_kind: Option<String>,
    actor: Option<Uuid>,
    request_id: Option<String>,
    operation: Option<String>,
    before_state: Option<Json<Value>>,
    after_state: Option<Json<Value>>,
}

impl TryFrom<ChangeRow> for ChangeLogEntry {
    type Error = StorageError;

    fn try_from(row: ChangeRow) -> Result<Self, Self::Error> {
        let change = match row.change_kind.as_str() {
            "insert" => ChangeKind::Insert,
            "update" => ChangeKind::Update,
            "delete" => ChangeKind::Delete,
            _ => return Err(StorageError::InvalidChangeKind(row.change_kind)),
        };
        let actor_kind = row
            .actor_kind
            .map(|kind| ActorKind::parse(&kind).ok_or(StorageError::InvalidActorKind(kind)))
            .transpose()?;
        let before = row.before_state.map(|state| state.0);
        let after = row.after_state.map(|state| state.0);
        Ok(Self {
            id: ChangeLogEntryId(row.id),
            occurred_at: row.occurred_at,
            transaction_id: row.transaction_id,
            table: row.table_name,
            record_key: row.record_key,
            change,
            resources: row.resources,
            actor_kind,
            actor: row.actor,
            request_id: row.request_id,
            operation: row.operation,
            delta: field_delta(before.as_ref(), after.as_ref()),
            before,
            after,
        })
    }
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use crate::Store;

    #[sqlx::test(migrations = "../../migrations")]
    async fn a_read_transaction_refuses_writes(pool: PgPool) {
        let store = Store::new(pool);
        let mut transaction = store.begin_read().await.unwrap();

        let write =
            sqlx::query("INSERT INTO organizations (id, name) VALUES (gen_random_uuid(), 'x')")
                .execute(&mut *transaction)
                .await;

        let error = write.unwrap_err();
        assert_eq!(
            error
                .as_database_error()
                .and_then(|error| error.code())
                .as_deref(),
            Some("25006"),
            "expected read_only_sql_transaction, got {error}"
        );
    }
}
