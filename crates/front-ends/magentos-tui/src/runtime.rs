//! The terminal, the event loop, and the I/O the core asks for.

use std::time::Duration;

use chrono::Utc;
use crossterm::{
    clipboard::CopyToClipboard,
    event::{Event, EventStream},
    execute,
};
use futures_util::StreamExt;
use magentos_client::{
    ApiClient, ApiError, StreamItem,
    oauth::{DEFAULT_CALLBACK_PORT, Loopback, open_browser},
};
use magentos_contracts::{
    AttemptActivityList, AttemptOutputQuery, ChangeLogStreamQuery, CompleteOAuthConnectionRequest,
    ConnectionOwner, ConnectionProvider, ConnectionResponse, LiveSnapshot, OAuthClient,
    PollDeviceAuthorizationRequest, StartDeviceAuthorizationRequest, StartOAuthConnectionRequest,
};
use ratatui::DefaultTerminal;
use thiserror::Error;
use tokio::{
    sync::mpsc::{UnboundedSender, unbounded_channel},
    task::JoinHandle,
    time::MissedTickBehavior,
};

use crate::core::live::{LiveEvent, Watch};
use crate::{
    core::{
        app::{App, Effect, Msg, StreamEvent},
        connect::{self, Method},
    },
    ui::{self, Chrome, keymap, theme::Theme},
};

/// Why the console could not start or had to stop.
#[derive(Debug, Error)]
pub enum TuiError {
    /// The token is an agent's or a member's; the change log stream and
    /// operator actions need the operator or an administrator.
    #[error(
        "the console needs the operator token or an administrator's sign-in; \
         MAGENTOS_TOKEN holds an agent's or a member's"
    )]
    NotOperator,
    /// The API refused or could not answer the first request.
    #[error("the Magentos API refused the console: {0}")]
    Api(#[from] ApiError),
    /// The terminal could not be read or drawn.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Runs the console until the operator quits.
///
/// The token is checked before the terminal is taken over, so a wrong token
/// or URL prints as a plain error.
pub async fn run(api: ApiClient) -> Result<(), TuiError> {
    let me = api.me().await?;
    if !me.principal.administers() {
        return Err(TuiError::NotOperator);
    }
    let chrome = Chrome {
        api: api.base_url().to_string(),
    };
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, api, &chrome, &Theme::from_env()).await;
    ratatui::restore();
    result
}

async fn event_loop(
    terminal: &mut DefaultTerminal,
    api: ApiClient,
    chrome: &Chrome,
    theme: &Theme,
) -> Result<(), TuiError> {
    let (sender, mut receiver) = unbounded_channel();
    let mut runtime = Runtime {
        api,
        sender,
        follower: None,
        watcher: None,
        browser: None,
    };
    let mut app = App::new(Utc::now());
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    runtime.perform(app.start());
    while !app.quit {
        terminal.draw(|frame| ui::draw(frame, &app, chrome, theme))?;
        let msg = tokio::select! {
            event = keys.next() => match event {
                Some(Ok(Event::Key(key))) => match keymap::action(app.mode(), key) {
                    Some(action) => Msg::Action(action),
                    None => continue,
                },
                // A resize or anything else only needs a redraw.
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(error.into()),
                None => break,
            },
            Some(msg) = receiver.recv() => msg,
            _ = tick.tick() => Msg::Tick(Utc::now()),
        };
        runtime.perform(app.update(msg));
        // Apply whatever else already arrived before drawing again.
        while let Ok(msg) = receiver.try_recv() {
            runtime.perform(app.update(msg));
        }
    }
    runtime.stop();
    Ok(())
}

/// Performs effects on tokio and reports their outcome as messages.
struct Runtime {
    api: ApiClient,
    sender: UnboundedSender<Msg>,
    follower: Option<JoinHandle<()>>,
    /// The attempt stream of the screen shown.
    watcher: Option<JoinHandle<()>>,
    /// The browser flow waiting for its redirect, holding the port.
    browser: Option<JoinHandle<()>>,
}

impl Runtime {
    fn perform(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let api = self.api.clone();
            let sender = self.sender.clone();
            match effect {
                Effect::Fetch(fetch) => {
                    tokio::spawn(async move {
                        let result = fetch.query.fetch(&api).await;
                        let _ = sender.send(Msg::Fetched { fetch, result });
                    });
                }
                Effect::Run { operation, key } => {
                    tokio::spawn(async move {
                        let result = operation.run(&api, &key).await;
                        let _ = sender.send(Msg::Ran {
                            operation,
                            key,
                            result,
                        });
                    });
                }
                Effect::Watch(watch) => {
                    self.cancel_watch();
                    self.watcher = watch.map(|watch| tokio::spawn(live(api, sender, watch)));
                }
                Effect::Follow => {
                    self.cancel_follow();
                    self.follower = Some(tokio::spawn(follow(api, sender)));
                }
                Effect::Copy(text) => {
                    // OSC 52: the terminal, even over SSH, sets its clipboard.
                    // A terminal that does not support it ignores the sequence.
                    let _ = execute!(std::io::stdout(), CopyToClipboard::to_clipboard_from(text));
                }
                Effect::Authorize {
                    method: Method::Device,
                    owner,
                    name,
                } => {
                    tokio::spawn(async move {
                        let result = match provider() {
                            Ok(provider) => {
                                let request = StartDeviceAuthorizationRequest {
                                    owner,
                                    provider,
                                    name,
                                    provider_config: serde_json::json!({}),
                                };
                                api.start_device_authorization(&request).await
                            }
                            Err(error) => Err(ApiError::validation(error)),
                        };
                        let _ = sender.send(Msg::DeviceStarted(result));
                    });
                }
                Effect::Authorize {
                    method: Method::Browser,
                    owner,
                    name,
                } => {
                    self.cancel_browser();
                    self.browser = Some(tokio::spawn(async move {
                        let result = browse(&api, &sender, owner, name).await;
                        let _ = sender.send(Msg::Connected(result));
                    }));
                }
                Effect::PollDevice(id) => {
                    tokio::spawn(async move {
                        let request = PollDeviceAuthorizationRequest { id };
                        let result = api.poll_device_authorization(&request).await;
                        let _ = sender.send(Msg::DevicePolled { id, result });
                    });
                }
                Effect::CancelBrowser => self.cancel_browser(),
                Effect::Open(url) => {
                    // The dialog shows the URL to open by hand when no
                    // browser starts, as over SSH.
                    let _ = open_browser(url.as_str());
                }
            }
        }
    }

    fn cancel_browser(&mut self) {
        if let Some(browser) = self.browser.take() {
            browser.abort();
        }
    }

    fn cancel_watch(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
    }

    fn cancel_follow(&mut self) {
        if let Some(follower) = self.follower.take() {
            follower.abort();
        }
    }

    fn stop(&mut self) {
        self.cancel_follow();
        self.cancel_watch();
        self.cancel_browser();
    }
}

fn provider() -> Result<ConnectionProvider, String> {
    ConnectionProvider::new(connect::PROVIDER).map_err(|error| error.to_string())
}

/// The browser flow: listens on localhost, asks the API for the provider's
/// page, waits for the redirect, and has the API exchange its code.
async fn browse(
    api: &ApiClient,
    sender: &UnboundedSender<Msg>,
    owner: ConnectionOwner,
    name: String,
) -> Result<ConnectionResponse, String> {
    // Listening first: the redirect may come back as soon as the page opens.
    let loopback = Loopback::bind(DEFAULT_CALLBACK_PORT)
        .await
        .map_err(|error| {
            format!("cannot listen on 127.0.0.1:{DEFAULT_CALLBACK_PORT} for the redirect: {error}")
        })?;
    let request = StartOAuthConnectionRequest {
        owner,
        provider: provider()?,
        name,
        provider_config: serde_json::json!({}),
        client: OAuthClient::Cli,
    };
    let started = api
        .start_oauth(&request)
        .await
        .map_err(|error| error.message)?;
    let _ = sender.send(Msg::BrowserStarted(started.authorization_url));
    let wait = Duration::from_secs(connect::BROWSER_WAIT_SECONDS.unsigned_abs());
    let callback = loopback
        .wait(wait)
        .await
        .map_err(|error| error.to_string())?;
    let request = CompleteOAuthConnectionRequest {
        state: callback.state,
        code: callback.code,
    };
    api.complete_oauth(&request)
        .await
        .map_err(|error| error.message)
}

/// How often what the streams do not carry is read again.
const LIVE_POLL: Duration = Duration::from_secs(5);

/// Reads the attempt stream of `watch` until the screen changes or the API
/// refuses.
async fn live(api: ApiClient, sender: UnboundedSender<Msg>, watch: Watch) {
    // The stream is read apart from the poll: dropping `next` half way would
    // lose what it had read.
    tokio::join!(
        read_stream(&api, &sender, watch),
        poll_beside(&api, &sender, watch)
    );
}

async fn read_stream(api: &ApiClient, sender: &UnboundedSender<Msg>, watch: Watch) {
    let mut stream = match watch {
        Watch::Fleet => api.attempt_activity_stream(),
        Watch::Attempt(task) => api.attempt_output_stream(task, AttemptOutputQuery::default()),
        Watch::Analytics => api.analytics_live_stream(),
    };
    loop {
        let (event, last) = match stream.next().await {
            Ok(StreamItem::Commit(data)) => {
                let event = match watch {
                    Watch::Fleet => serde_json::from_str::<AttemptActivityList>(&data.data)
                        .map(|list| LiveEvent::Fleet(list.attempts)),
                    Watch::Attempt(_) => serde_json::from_str(&data.data).map(LiveEvent::Output),
                    Watch::Analytics => serde_json::from_str::<LiveSnapshot>(&data.data)
                        .map(|snapshot| LiveEvent::Analytics(Box::new(snapshot))),
                };
                let event = event.unwrap_or_else(|error| LiveEvent::Failed(error.to_string()));
                (event, false)
            }
            Ok(StreamItem::Retrying { error, .. }) => (LiveEvent::Failed(error.message), false),
            Ok(StreamItem::Connected | StreamItem::Lost { .. }) => continue,
            Err(error) => (LiveEvent::Failed(error.message), true),
        };
        if sender.send(Msg::Live(event)).is_err() || last {
            return;
        }
    }
}

/// The drains and messages, which no stream carries. A failed read is tried
/// again next time.
async fn poll_beside(api: &ApiClient, sender: &UnboundedSender<Msg>, watch: Watch) {
    // The live snapshot carries all it shows.
    if watch == Watch::Analytics {
        return;
    }
    let mut every = tokio::time::interval(LIVE_POLL);
    loop {
        every.tick().await;
        let event = match watch {
            Watch::Fleet => api
                .agent_drains()
                .await
                .map(|list| LiveEvent::Draining(list.agents)),
            Watch::Attempt(task) => api
                .attempt_messages(task)
                .await
                .map(|list| LiveEvent::Messages(list.messages)),
            Watch::Analytics => return,
        };
        if let Ok(event) = event
            && sender.send(Msg::Live(event)).is_err()
        {
            return;
        }
    }
}

/// Follows the change log from the next commit, reporting it as messages
/// until the stream stops for good or the console closes.
async fn follow(api: ApiClient, sender: UnboundedSender<Msg>) {
    let mut stream = api.change_log_stream(ChangeLogStreamQuery::default());
    loop {
        let (event, last) = match stream.next().await {
            Ok(StreamItem::Connected) => (StreamEvent::Connected, false),
            Ok(StreamItem::Commit(commit)) => match commit.decode() {
                Ok(commit) => (StreamEvent::Commit(Box::new(commit)), false),
                Err(_) => (StreamEvent::Unreadable, false),
            },
            Ok(StreamItem::Lost { reason, .. }) => (StreamEvent::Lost(reason), false),
            Ok(StreamItem::Retrying { error, .. }) => (StreamEvent::Retrying(error.message), false),
            Err(error) => (StreamEvent::Ended(error), true),
        };
        if sender.send(Msg::Stream(event)).is_err() || last {
            return;
        }
    }
}
