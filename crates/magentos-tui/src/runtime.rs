//! The terminal, the event loop, and the I/O the core asks for.

use std::time::Duration;

use chrono::Utc;
use crossterm::{
    clipboard::CopyToClipboard,
    event::{Event, EventStream},
    execute,
};
use futures_util::StreamExt;
use magentos_client::{ApiClient, ApiError, StreamItem};
use magentos_contracts::{ChangeLogStreamQuery, Principal};
use ratatui::DefaultTerminal;
use thiserror::Error;
use tokio::{
    sync::mpsc::{UnboundedSender, unbounded_channel},
    task::JoinHandle,
    time::MissedTickBehavior,
};

use crate::{
    core::app::{App, Effect, Msg, StreamEvent},
    ui::{self, Chrome, keymap, theme::Theme},
};

/// Why the console could not start or had to stop.
#[derive(Debug, Error)]
pub enum TuiError {
    /// The token is an agent's; the change log stream and operator actions
    /// need the operator token.
    #[error("the console needs the operator token; MAGENTOS_TOKEN holds an agent token")]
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
    if !matches!(me.principal, Principal::Operator { .. }) {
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
                Effect::Follow => {
                    self.stop();
                    self.follower = Some(tokio::spawn(follow(api, sender)));
                }
                Effect::Copy(text) => {
                    // OSC 52: the terminal, even over SSH, sets its clipboard.
                    // A terminal that does not support it ignores the sequence.
                    let _ = execute!(std::io::stdout(), CopyToClipboard::to_clipboard_from(text));
                }
            }
        }
    }

    fn stop(&mut self) {
        if let Some(follower) = self.follower.take() {
            follower.abort();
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
