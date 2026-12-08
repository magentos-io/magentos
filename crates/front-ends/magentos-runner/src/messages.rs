//! Messages people send to the agent while it works (docs/RUNNER.md,
//! "Messages"). They reach the model as text: the runner never runs them.

use std::collections::HashSet;

use magentos_contracts::{AgentSignals, HeldLease, PendingMessage};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// The messages of one attempt, each handed out once.
pub struct Mailbox {
    signals: watch::Receiver<AgentSignals>,
    lease: HeldLease,
    taken: HashSet<Uuid>,
}

impl Mailbox {
    /// The mailbox of the attempt holding `lease`.
    pub fn new(signals: watch::Receiver<AgentSignals>, lease: HeldLease) -> Self {
        Self {
            signals,
            lease,
            taken: HashSet::new(),
        }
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
    /// lets the harness exit. `turns` counts the turns that ended. Never
    /// returns, so it runs beside the wait for the process.
    pub async fn converse(
        &mut self,
        input: mpsc::UnboundedSender<String>,
        mut turns: watch::Receiver<u64>,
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
                    if ended.is_err() || !self.has_mail() {
                        break;
                    }
                }
            }
        }
        drop(input);
        std::future::pending().await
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
        let (turns, ended) = watch::channel(0);
        let mut mailbox = Mailbox::new(receiver, lease);
        let feeding = tokio::spawn(async move { mailbox.converse(input, ended, |_| {}).await });

        signals.send_modify(|signals| signals.messages = vec![message(1), message(2)]);
        assert_eq!(written.recv().await.unwrap(), user_line("stop\nnow"));
        // The same snapshot again repeats nothing; the turn's end closes.
        signals.send_modify(|_| {});
        turns.send_modify(|count| *count += 1);
        assert_eq!(written.recv().await, None);
        feeding.abort();
    }
}
