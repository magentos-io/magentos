//! Following a server-sent event feed across dropped connections: the change
//! log, and the output and activity of attempts. For the latter, a
//! [`Commit`] holds the event's JSON.

use std::{collections::VecDeque, time::Duration};

use magentos_contracts::{ChangeLogCommit, ChangeLogStreamQuery};
use reqwest::header::ACCEPT;
use serde::Serialize;
use url::Url;

use crate::{ApiClient, error::ApiError, sse};

/// Longest silence before a connection counts as dead. The API sends a
/// keep-alive comment every 15 seconds.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// First pause before reconnecting; it doubles after each failed attempt.
const MIN_RECONNECT_PAUSE: Duration = Duration::from_secs(1);
const MAX_RECONNECT_PAUSE: Duration = Duration::from_secs(30);

/// One committed transaction, as the API sent it.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    /// The commit as JSON, unchanged: a [`ChangeLogCommit`].
    pub data: String,
}

impl Commit {
    /// Decodes the commit.
    pub fn decode(&self) -> Result<ChangeLogCommit, serde_json::Error> {
        serde_json::from_str(&self.data)
    }
}

/// What [`ChangeLogStream::next`] reports.
#[derive(Debug)]
pub enum StreamItem {
    /// The API accepted a connection. Every later commit arrives as an event,
    /// so read the state you display over REST only after the first one.
    Connected,
    /// A transaction committed.
    Commit(Commit),
    /// The open connection ended, broke, or went silent. The next call
    /// reconnects after `retry_in`, resuming after the last event received.
    Lost { reason: String, retry_in: Duration },
    /// A reconnection failed in a way that may pass, such as the API being
    /// down. The next call tries again after `retry_in`, which doubles up to
    /// 30 seconds.
    Retrying { error: ApiError, retry_in: Duration },
}

/// The change log stream, from [`ApiClient::change_log_stream`].
///
/// Each reconnection sends the last event ID received as `Last-Event-ID`, so
/// no commit is missed or repeated.
pub struct ChangeLogStream<Q = ChangeLogStreamQuery> {
    client: ApiClient,
    url: Url,
    query: Q,
    /// The event reported; others are skipped.
    event: &'static str,
    /// Last event ID received, sent back to resume.
    last_event_id: Option<String>,
    /// Whether any connection was accepted.
    opened: bool,
    /// The connection being read.
    open: Option<Open>,
    /// Pause after the next failed reconnection.
    pause: Duration,
    /// Pause owed before the next connection attempt.
    wait: Option<Duration>,
}

/// An accepted connection and the events read from it but not yet reported.
struct Open {
    response: reqwest::Response,
    parser: sse::Parser,
    ready: VecDeque<sse::Event>,
}

impl<Q: Serialize> ChangeLogStream<Q> {
    pub(crate) fn new(client: ApiClient, url: Url, query: Q, event: &'static str) -> Self {
        Self {
            client,
            url,
            query,
            event,
            last_event_id: None,
            opened: false,
            open: None,
            pause: MIN_RECONNECT_PAUSE,
            wait: None,
        }
    }

    /// The last event ID received: the position this stream resumes after.
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    /// Waits for the next item, connecting or reconnecting first if needed.
    ///
    /// Fails when the first connection fails, which is a mistake to report,
    /// such as a wrong URL or token, rather than an outage to wait out. Fails
    /// too when the API refuses a reconnection for good, for example over a
    /// revoked token. The stream cannot continue after either.
    pub async fn next(&mut self) -> Result<StreamItem, ApiError> {
        loop {
            let Some(open) = &mut self.open else {
                if let Some(pause) = self.wait {
                    tokio::time::sleep(pause).await;
                    self.wait = None;
                }
                match self.connect().await {
                    Ok(open) => {
                        self.open = Some(open);
                        self.opened = true;
                        return Ok(StreamItem::Connected);
                    }
                    Err(error) if !self.opened || !error.retryable => return Err(error),
                    Err(error) => {
                        let retry_in = self.pause;
                        self.pause = (retry_in * 2).min(MAX_RECONNECT_PAUSE);
                        self.wait = Some(retry_in);
                        return Ok(StreamItem::Retrying { error, retry_in });
                    }
                }
            };

            if let Some(event) = open.ready.pop_front() {
                if let Some(id) = event.id {
                    self.last_event_id = Some(id);
                }
                // The opening frame carries only the start position.
                if event.event.as_deref() == Some(self.event) {
                    return Ok(StreamItem::Commit(Commit { data: event.data }));
                }
                continue;
            }

            let reason = match tokio::time::timeout(IDLE_TIMEOUT, open.response.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    let events = open.parser.push(&chunk);
                    open.ready.extend(events);
                    continue;
                }
                Ok(Ok(None)) => "ended".to_owned(),
                Ok(Err(error)) => format!("broke: {error}"),
                Err(_) => "went silent".to_owned(),
            };
            self.open = None;
            // The connection worked, so back off afresh.
            self.pause = MIN_RECONNECT_PAUSE;
            self.wait = Some(MIN_RECONNECT_PAUSE);
            return Ok(StreamItem::Lost {
                reason,
                retry_in: MIN_RECONNECT_PAUSE,
            });
        }
    }

    /// Opens one connection, resuming after the last event received.
    async fn connect(&self) -> Result<Open, ApiError> {
        let mut request = self
            .client
            .authorize(
                self.client
                    .http()
                    .get(self.url.clone())
                    .query(&self.query)
                    .header(ACCEPT, "text/event-stream"),
            )
            .await?;
        if let Some(id) = &self.last_event_id {
            request = request.header("last-event-id", id);
        }
        let response = match tokio::time::timeout(IDLE_TIMEOUT, request.send()).await {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => return Err(ApiError::unreachable(error.is_timeout())),
            Err(_) => return Err(ApiError::unreachable(true)),
        };
        if !response.status().is_success() {
            return Err(ApiError::from_response(response).await);
        }
        Ok(Open {
            response,
            parser: sse::Parser::default(),
            ready: VecDeque::new(),
        })
    }
}
