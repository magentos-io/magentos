//! The control plane's history, read once from `GET /v1/events`, for what the
//! bus no longer retains (docs/API.md, "Reading the event history").
//!
//! An operator runs it (`magentos-analytics backfill`) with a token that may
//! read the history, so the service itself holds no credential of the
//! control plane. It resumes where it stopped, and events read from both the
//! history and the bus are applied once.

use magentos_contracts::{EVENT_SOURCE, ListEventsResponse, Trust};
use thiserror::Error;
use url::Url;

use crate::{
    db,
    pipeline::{ApplyError, Pipeline},
};

/// Events asked per page.
const PAGE: u32 = 500;

/// Why the backfill stopped early. It resumes from the last page applied.
#[derive(Debug, Error)]
pub enum BackfillError {
    /// The control plane could not be asked, or refused.
    #[error("the control plane's history: {0}")]
    Http(#[from] reqwest::Error),
    /// The API's URL cannot be used.
    #[error("the API's URL: {0}")]
    Url(#[from] url::ParseError),
    /// An event could not be applied.
    #[error(transparent)]
    Apply(#[from] ApplyError),
    /// The database failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// What a backfill did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BackfillReport {
    /// Events read from the history.
    pub read: usize,
    /// The position it reached, from which the next run resumes.
    pub position: i64,
}

/// Reads the history after the position reached last time, up to its end,
/// from the API at `api_url` with `token`.
pub async fn run(
    pipeline: &Pipeline,
    api_url: &Url,
    token: &str,
) -> Result<BackfillReport, BackfillError> {
    let http = reqwest::Client::new();
    let endpoint = api_url.join("v1/events")?;
    let mut report = BackfillReport {
        read: 0,
        position: position(pipeline).await?,
    };
    loop {
        let page: ListEventsResponse = http
            .get(endpoint.clone())
            .query(&[
                ("after", report.position.to_string()),
                ("limit", PAGE.to_string()),
            ])
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        for event in page.events {
            pipeline.apply(event, Trust::Observed).await?;
            report.read += 1;
        }
        report.position = page.next_after;
        save(pipeline, report.position).await?;
        tracing::info!(
            read = report.read,
            position = report.position,
            "backfilling"
        );
        if !page.has_more {
            return Ok(report);
        }
    }
}

async fn position(pipeline: &Pipeline) -> Result<i64, sqlx::Error> {
    Ok(
        sqlx::query_scalar("SELECT next_after FROM backfill_state WHERE source = $1")
            .bind(EVENT_SOURCE)
            .fetch_optional(pipeline.pool())
            .await?
            .unwrap_or(0),
    )
}

async fn save(pipeline: &Pipeline, position: i64) -> Result<(), sqlx::Error> {
    let mut transaction = db::begin_change(pipeline.pool(), "events.backfill", None).await?;
    sqlx::query(
        "INSERT INTO backfill_state (source, next_after) VALUES ($1, $2)
         ON CONFLICT (source) DO UPDATE SET next_after = EXCLUDED.next_after, updated_at = now()",
    )
    .bind(EVENT_SOURCE)
    .bind(position)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}
