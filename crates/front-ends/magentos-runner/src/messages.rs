//! Messages people send to the agent while it works (docs/RUNNER.md,
//! "Messages" and "Questions"). They reach the model as text: the runner never
//! runs them.

use std::{collections::HashSet, time::Duration};

use magentos_contracts::{AgentSignals, HeldLease, PendingMessage};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

use crate::process::Turns;

/// The line a model ends its reply with when it cannot go on without an
/// answer from the people watching.
pub const ASK_MARKER: &str = "[waiting for your reply]";

/// Whether `text`, what a model said last, ends on a question for the people
/// watching: its last non-blank line is [`ASK_MARKER`].
pub fn asks_for_reply(text: &str) -> bool {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| line.trim().eq_ignore_ascii_case(ASK_MARKER))
}

/// Whether the last lines a harness printed, which may follow its reply
/// with a summary of its own, end on a question for the people watching.
pub fn tail_asks_for_reply(tail: &str) -> bool {
    tail.lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(8)
        .any(|line| line.trim().eq_ignore_ascii_case(ASK_MARKER))
}

/// `prompt` with how to ask the people watching a question, when the runner
/// waits for their reply.
pub fn with_questions(mut prompt: String, reply_wait: Duration) -> String {
    if !reply_wait.is_zero() {
        prompt.push_str(&format!(
            "\n\n## Questions\n\nPeople may be watching this task and can answer you. Ask only \
             when you cannot go on without them: ask your question, then end your reply with \
             a line holding only `{ASK_MARKER}`. You get their answer as a message. Without \
             it in about {} minutes, go on with your best judgement.\n",
            reply_wait.as_secs().div_ceil(60)
        ));
    }
    prompt
}

/// The messages of one attempt, each handed out once.
pub struct Mailbox {
    signals: watch::Receiver<AgentSignals>,
    lease: HeldLease,
    taken: HashSet<Uuid>,
    always_waits: bool,
}

impl Mailbox {
    /// The mailbox of the attempt holding `lease`.
    pub fn new(signals: watch::Receiver<AgentSignals>, lease: HeldLease) -> Self {
        Self {
            signals,
            lease,
            taken: HashSet::new(),
            always_waits: false,
        }
    }

    /// The mailbox of a discussion: every turn waits for the person's reply,
    /// whether the model asked a question or not.
    pub fn always_waiting(mut self) -> Self {
        self.always_waits = true;
        self
    }

    fn waiting(&self) -> Vec<PendingMessage> {
        self.signals
            .borrow()
            .messages
            .iter()
            .filter(|message| {
                message.task_id == self.lease.task_id
                    && message.lease_epoch == self.lease.lease_epoch
                    && !self.taken.contains(&message.id)
            })
            .cloned()
            .collect()
    }

    /// Whether a message waits.
    pub fn has_mail(&self) -> bool {
        !self.waiting().is_empty()
    }

    /// The messages not handed out yet.
    pub fn take(&mut self) -> Vec<PendingMessage> {
        let messages = self.waiting();
        self.taken.extend(messages.iter().map(|message| message.id));
        messages
    }

    /// Feeds a harness that reads messages while it works: each as it comes,
    /// to `input`, and closes it once a turn ends with nothing waiting, which
    /// lets the harness exit. A turn that ends on a question keeps the input
    /// open for `reply_wait` at most, after calling `asking`, so a reply can
    /// reach the model. Never returns, so it runs beside the wait for the
    /// process.
    pub async fn converse(
        &mut self,
        input: mpsc::UnboundedSender<String>,
        mut turns: watch::Receiver<Turns>,
        reply_wait: Duration,
        mut asking: impl FnMut(Duration),
        mut delivered: impl FnMut(&PendingMessage),
    ) {
        let mut signals = self.signals.clone();
        let mut listening = true;
        loop {
            for message in self.take() {
                if input.send(user_line(&message.body)).is_ok() {
                    delivered(&message);
                }
            }
            tokio::select! {
                changed = signals.changed(), if listening => listening = changed.is_ok(),
                ended = turns.changed() => {
                    if ended.is_err() {
                        break;
                    }
                    if self.has_mail() {
                        continue;
                    }
                    let asks = self.always_waits || turns.borrow_and_update().asks;
                    if !asks || reply_wait.is_zero() {
                        break;
                    }
                    asking(reply_wait);
                    if !self.wait_for_mail(reply_wait).await {
                        break;
                    }
                }
            }
        }
        drop(input);
        std::future::pending().await
    }

    /// Waits `wait` at most for a message; whether one came.
    pub async fn wait_for_mail(&self, wait: Duration) -> bool {
        let mut signals = self.signals.clone();
        let arrived = async {
            while !self.has_mail() {
                if signals.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        };
        tokio::time::timeout(wait, arrived).await.is_ok()
    }
}

/// `text` as one line of Claude Code's `stream-json` input.
pub fn user_line(text: &str) -> String {
    let line = serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": text },
    });
    format!("{line}\n")
}

/// `prompt` with the messages that came before the harness started.
pub fn with_messages(mut prompt: String, messages: &[PendingMessage]) -> String {
    if !messages.is_empty() {
        prompt.push_str("\n\n## Messages from the people watching this task\n");
        for message in messages {
            prompt.push('\n');
            prompt.push_str(&message.body);
            prompt.push('\n');
        }
    }
    prompt
}

#[cfg(test)]
mod tests {
    use magentos_contracts::TaskId;

    use super::*;

    #[tokio::test]
    async fn a_message_is_fed_once_and_input_closes_after_a_quiet_turn() {
        let lease = HeldLease {
            task_id: TaskId(Uuid::new_v4()),
            lease_epoch: 1,
        };
        let message = |lease_epoch| PendingMessage {
            id: Uuid::new_v4(),
            task_id: lease.task_id,
            lease_epoch,
            body: "stop\nnow".to_owned(),
        };
        let (signals, receiver) = watch::channel(AgentSignals::default());
        let (input, mut written) = mpsc::unbounded_channel();
        let (turns, ended) = watch::channel(Turns::default());
        let mut mailbox = Mailbox::new(receiver, lease);
        let feeding = tokio::spawn(async move {
            mailbox
                .converse(input, ended, Duration::from_secs(60), |_| {}, |_| {})
                .await
        });

        signals.send_modify(|signals| signals.messages = vec![message(1), message(2)]);
        assert_eq!(written.recv().await.unwrap(), user_line("stop\nnow"));
        // The same snapshot again repeats nothing; the turn's end closes.
        signals.send_modify(|_| {});
        turns.send_modify(|turns| turns.ended += 1);
        assert_eq!(written.recv().await, None);
        feeding.abort();
    }

    fn held() -> (HeldLease, impl Fn(&str) -> PendingMessage) {
        let lease = HeldLease {
            task_id: TaskId(Uuid::new_v4()),
            lease_epoch: 1,
        };
        let message = move |body: &str| PendingMessage {
            id: Uuid::new_v4(),
            task_id: lease.task_id,
            lease_epoch: 1,
            body: body.to_owned(),
        };
        (lease, message)
    }

    #[tokio::test]
    async fn a_question_keeps_the_input_open_until_the_reply_reaches_the_model() {
        let (lease, message) = held();
        let (signals, receiver) = watch::channel(AgentSignals::default());
        let (input, mut written) = mpsc::unbounded_channel();
        let (turns, ended) = watch::channel(Turns::default());
        let (asked, mut asks) = mpsc::unbounded_channel();
        let mut mailbox = Mailbox::new(receiver, lease);
        let feeding = tokio::spawn(async move {
            mailbox
                .converse(
                    input,
                    ended,
                    Duration::from_secs(60),
                    move |wait| {
                        let _ = asked.send(wait);
                    },
                    |_| {},
                )
                .await
        });

        turns.send_modify(|turns| {
            turns.ended += 1;
            turns.asks = true;
        });
        assert_eq!(asks.recv().await, Some(Duration::from_secs(60)));
        signals.send_modify(|signals| signals.messages = vec![message("use Postgres")]);
        assert_eq!(written.recv().await.unwrap(), user_line("use Postgres"));
        // The answered turn ends without a question: the input closes.
        turns.send_modify(|turns| {
            turns.ended += 1;
            turns.asks = false;
        });
        assert_eq!(written.recv().await, None);
        feeding.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_question_closes_the_input_after_the_wait() {
        let (lease, _) = held();
        let (_signals, receiver) = watch::channel(AgentSignals::default());
        let (input, mut written) = mpsc::unbounded_channel();
        let (turns, ended) = watch::channel(Turns::default());
        let mut mailbox = Mailbox::new(receiver, lease);
        let feeding = tokio::spawn(async move {
            mailbox
                .converse(input, ended, Duration::from_secs(60), |_| {}, |_| {})
                .await
        });

        turns.send_modify(|turns| {
            turns.ended += 1;
            turns.asks = true;
        });
        // Paused time runs ahead to the end of the wait.
        assert_eq!(written.recv().await, None);
        feeding.abort();
    }

    #[test]
    fn only_a_last_line_holding_the_marker_asks() {
        assert!(asks_for_reply(
            "Which database?\n[waiting for your reply]\n"
        ));
        assert!(asks_for_reply("Which one?\n  [Waiting for your reply]  "));
        assert!(!asks_for_reply(
            "Done. I wrote [waiting for your reply] in the docs."
        ));
        assert!(!asks_for_reply(
            "[waiting for your reply]\nNever mind, done."
        ));
        assert!(!asks_for_reply(""));
        assert!(tail_asks_for_reply(
            "Which one?\n[waiting for your reply]\ntokens used: 1200"
        ));
        assert!(!tail_asks_for_reply("All done.\ntokens used: 1200"));
    }

    #[test]
    fn the_prompt_explains_how_to_ask_only_when_the_runner_waits() {
        let asked = with_questions("Do it".to_owned(), Duration::from_secs(300));
        assert!(asked.contains(ASK_MARKER) && asked.contains("about 5 minutes"));
        assert_eq!(with_questions("Do it".to_owned(), Duration::ZERO), "Do it");
    }
}
