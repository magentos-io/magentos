//! What runners are doing now: the fleet, one attempt's output, and the
//! analytics service's live snapshot. The runtime reads it from the attempt
//! and analytics streams; nothing here is cached by the store, since each
//! snapshot replaces the last.

use magentos_contracts::{
    AgentId, AttemptActivity, AttemptMessage, AttemptOutputPage, LiveSnapshot, OutputLine, TaskId,
};

/// Output lines kept for the screen.
const TAIL: usize = 2000;

/// What the console wants streamed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Watch {
    /// Every live attempt.
    Fleet,
    /// One task's latest attempt.
    Attempt(TaskId),
    /// What analytics sees going on now.
    Analytics,
}

/// News from the stream being watched.
#[derive(Debug)]
pub enum LiveEvent {
    Fleet(Vec<AttemptActivity>),
    Draining(Vec<AgentId>),
    Output(AttemptOutputPage),
    Messages(Vec<AttemptMessage>),
    Analytics(Box<LiveSnapshot>),
    /// The stream cannot be read; it says why.
    Failed(String),
}

/// The latest of what was streamed.
#[derive(Debug, Default)]
pub struct Live {
    pub attempts: Vec<AttemptActivity>,
    pub draining: Vec<AgentId>,
    /// The epoch of the output shown; 0 before any.
    pub epoch: i64,
    pub lines: Vec<OutputLine>,
    pub messages: Vec<AttemptMessage>,
    /// The analytics service's latest snapshot.
    pub analytics: Option<LiveSnapshot>,
    pub error: Option<String>,
}

impl Live {
    /// Forgets the attempt shown, before another is watched.
    pub fn clear_attempt(&mut self) {
        self.epoch = 0;
        self.lines.clear();
        self.messages.clear();
    }

    pub fn apply(&mut self, event: LiveEvent) {
        match event {
            LiveEvent::Fleet(attempts) => {
                self.attempts = attempts;
                self.error = None;
            }
            LiveEvent::Draining(agents) => self.draining = agents,
            LiveEvent::Output(page) => {
                // A new attempt starts its own output.
                if page.lease_epoch != self.epoch {
                    self.epoch = page.lease_epoch;
                    self.lines.clear();
                }
                self.lines.extend(page.lines);
                let excess = self.lines.len().saturating_sub(TAIL);
                self.lines.drain(..excess);
                self.error = None;
            }
            LiveEvent::Messages(messages) => self.messages = messages,
            LiveEvent::Analytics(snapshot) => {
                self.analytics = Some(*snapshot);
                self.error = None;
            }
            LiveEvent::Failed(error) => self.error = Some(error),
        }
    }

    /// The live attempt of `agent`, if it has one.
    pub fn attempt_of(&self, agent: AgentId) -> Option<&AttemptActivity> {
        self.attempts
            .iter()
            .find(|attempt| attempt.agent_id == agent)
    }
}
