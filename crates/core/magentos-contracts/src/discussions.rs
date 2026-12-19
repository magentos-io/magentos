//! Discussions: talking with an agent before there is a ticket.
//!
//! A discussion is a task of kind [`TaskKind::Discussion`], assigned to one
//! agent. Its runner works read-only: no push, no checks, no change. When the
//! agent believes it understands the problem it proposes a [`TicketSpec`]; a
//! person reads it, may edit it, and accepts it, which creates the work task
//! and closes the discussion. The agent never creates tickets itself.
//!
//! The spec is all the work task carries: the agent that executes it starts
//! from a fresh context, so the spec must stand on its own.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    AgentId, MAX_TASK_DESCRIPTION_LENGTH, MAX_TRACKER_TITLE_LENGTH, ProposalId,
    TaskExternalLinkRequest, TaskId, UserId, ValidationError, validate_code_path, validate_git_sha,
    validate_lease_epoch, validate_required, validate_task_priority,
};

/// Longest goal of a ticket spec, in characters.
pub const MAX_SPEC_GOAL_LENGTH: usize = 16_000;
/// Most entries in one list of a ticket spec.
pub const MAX_SPEC_LIST_ITEMS: usize = 20;
/// Longest entry of a list of a ticket spec, in characters.
pub const MAX_SPEC_ITEM_LENGTH: usize = 500;

/// What a task asks of the agent that takes it.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum TaskKind {
    /// Change the repository: the agent proposes a change, checks run.
    #[default]
    Work,
    /// Talk with a person to understand a problem, read-only, and propose a
    /// ticket. Nothing is pushed, and the task stays off the board.
    Discussion,
    /// Run every check of a repository on a change's commit and report each
    /// one. Only agents that offer the `test` role take it.
    Test,
    /// Read a change and approve or reject it. Only agents that offer the
    /// `review` role take it, and never the change's author.
    Review,
    /// Read the repository and the goal and propose design options, asking a
    /// person where several are viable. Read-only, like a discussion; only an
    /// agent with the `architect` duty takes it.
    Design,
    /// Size and order a goal into subtasks. Read-only; only an agent with the
    /// `planner` duty takes it.
    Plan,
    /// Drive a flow: advance its steps and gather their results. Read-only;
    /// only an agent with the `orchestrator` duty takes it.
    Orchestrate,
}

impl TaskKind {
    /// Every kind.
    pub const ALL: [Self; 7] = [
        Self::Work,
        Self::Discussion,
        Self::Test,
        Self::Review,
        Self::Design,
        Self::Plan,
        Self::Orchestrate,
    ];

    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Discussion => "discussion",
            Self::Test => "test",
            Self::Review => "review",
            Self::Design => "design",
            Self::Plan => "plan",
            Self::Orchestrate => "orchestrate",
        }
    }

    /// Whether the task verifies a change another task proposed.
    pub fn is_verification(self) -> bool {
        matches!(self, Self::Test | Self::Review)
    }

    /// Whether the task is worked read-only: the agent proposes something to
    /// a person and pushes nothing.
    pub fn is_read_only(self) -> bool {
        matches!(
            self,
            Self::Discussion | Self::Design | Self::Plan | Self::Orchestrate
        )
    }

    /// The kind stored as `value`.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

/// A ticket as an agent proposes it from a discussion, and as a person
/// accepts it: everything the agent that executes it will know.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TicketSpec {
    /// Concise title, at most [`MAX_TRACKER_TITLE_LENGTH`] characters so it can
    /// open an issue.
    pub title: String,
    /// What to change and why, as the discussion settled it.
    pub goal: String,
    /// How a reviewer tells the work is done, one verifiable statement each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub acceptance_criteria: Vec<String>,
    /// Repository paths the work is expected to touch, such as `src/lib.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub paths: Vec<String>,
    /// What the work must not do, so the agent does not guess.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub out_of_scope: Vec<String>,
    /// What the discussion left open: the agent asks instead of assuming.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<String>>"))]
    pub open_questions: Vec<String>,
    /// Existing tasks the ticket relates to, such as a duplicate or a prerequisite.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<TaskId>>"))]
    pub related_tasks: Vec<TaskId>,
}

impl TicketSpec {
    /// The description of the work task, and the body of its issue: the goal,
    /// then one Markdown section per list that is not empty.
    pub fn description(&self) -> String {
        let mut text = self.goal.trim().to_owned();
        let mut section = |heading: &str, items: Vec<String>| {
            if items.is_empty() {
                return;
            }
            let _ = write!(text, "\n\n## {heading}\n");
            for item in items {
                let _ = write!(text, "\n- {item}");
            }
        };
        let trimmed = |items: &[String]| items.iter().map(|item| item.trim().to_owned()).collect();
        section(
            "Acceptance criteria",
            self.acceptance_criteria
                .iter()
                .map(|item| format!("[ ] {}", item.trim()))
                .collect(),
        );
        section(
            "Paths",
            self.paths.iter().map(|path| format!("`{path}`")).collect(),
        );
        section("Out of scope", trimmed(&self.out_of_scope));
        section("Open questions", trimmed(&self.open_questions));
        section(
            "Related tasks",
            self.related_tasks
                .iter()
                .map(|task| task.0.to_string())
                .collect(),
        );
        text
    }
}

/// Verifies a ticket spec: a title and a goal, bounded lists of non-blank
/// entries, paths inside the repository, and a description that fits a task.
pub fn validate_ticket_spec(spec: &TicketSpec) -> Result<(), ValidationError> {
    validate_required("title", &spec.title)?;
    if spec.title.chars().count() > MAX_TRACKER_TITLE_LENGTH {
        return Err(ValidationError::TooLong {
            field: "title",
            max: MAX_TRACKER_TITLE_LENGTH,
        });
    }
    validate_required("goal", &spec.goal)?;
    if spec.goal.chars().count() > MAX_SPEC_GOAL_LENGTH {
        return Err(ValidationError::TooLong {
            field: "goal",
            max: MAX_SPEC_GOAL_LENGTH,
        });
    }
    for (field, items) in [
        ("acceptance_criteria", &spec.acceptance_criteria),
        ("paths", &spec.paths),
        ("out_of_scope", &spec.out_of_scope),
        ("open_questions", &spec.open_questions),
    ] {
        validate_spec_list(field, items)?;
    }
    for path in &spec.paths {
        validate_code_path(path)?;
    }
    if spec.related_tasks.len() > MAX_SPEC_LIST_ITEMS {
        return Err(ValidationError::InvalidTicketSpec(
            "related_tasks holds at most 20 tasks",
        ));
    }
    if spec.description().chars().count() > MAX_TASK_DESCRIPTION_LENGTH {
        return Err(ValidationError::TooLong {
            field: "description",
            max: MAX_TASK_DESCRIPTION_LENGTH,
        });
    }
    Ok(())
}

fn validate_spec_list(field: &'static str, items: &[String]) -> Result<(), ValidationError> {
    if items.len() > MAX_SPEC_LIST_ITEMS {
        return Err(ValidationError::InvalidTicketSpec(
            "a list of a ticket spec holds at most 20 entries",
        ));
    }
    for item in items {
        validate_required(field, item)?;
        if item.chars().count() > MAX_SPEC_ITEM_LENGTH {
            return Err(ValidationError::TooLong {
                field,
                max: MAX_SPEC_ITEM_LENGTH,
            });
        }
    }
    Ok(())
}

/// `POST /v1/tasks/{task_id}/proposals`: the agent holding a discussion's
/// lease proposes a ticket. It supersedes the proposal still pending, if any.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct ProposeTicketRequest {
    /// Fencing epoch returned by the claim; stale epochs are rejected.
    pub lease_epoch: i64,
    /// The ticket proposed.
    pub spec: TicketSpec,
}

/// Verifies a proposal: a valid epoch and a valid spec.
pub fn validate_propose_ticket(request: &ProposeTicketRequest) -> Result<(), ValidationError> {
    validate_lease_epoch(request.lease_epoch)?;
    validate_ticket_spec(&request.spec)
}

/// What became of a proposed ticket.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ProposalStatus {
    /// Waiting for a person to accept it.
    Pending,
    /// A person accepted it: the work task exists.
    Accepted,
    /// The agent proposed another one after it.
    Superseded,
    /// The discussion closed without accepting it.
    Dismissed,
}

impl ProposalStatus {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Superseded => "superseded",
            Self::Dismissed => "dismissed",
        }
    }

    /// The status stored as `value`.
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Pending,
            Self::Accepted,
            Self::Superseded,
            Self::Dismissed,
        ]
        .into_iter()
        .find(|status| status.as_str() == value)
    }
}

/// A ticket an agent proposed from a discussion.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TicketProposal {
    /// Stable proposal identifier.
    pub id: ProposalId,
    /// The discussion it came from.
    pub task_id: TaskId,
    /// The agent that proposed it.
    pub agent_id: AgentId,
    /// The ticket, as proposed.
    pub spec: TicketSpec,
    /// What became of it.
    pub status: ProposalStatus,
    /// When the agent proposed it.
    pub created_at: DateTime<Utc>,
    /// When a person accepted it or the discussion closed, if either happened.
    pub decided_at: Option<DateTime<Utc>>,
    /// Who accepted it, once accepted.
    pub decided_by: Option<UserId>,
    /// The work task created from it, once accepted.
    pub created_task_id: Option<TaskId>,
}

/// `GET /v1/tasks/{task_id}/proposals`: a discussion's proposals, oldest first.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TicketProposalList {
    /// The proposals.
    pub proposals: Vec<TicketProposal>,
}

/// `POST /v1/tasks/{task_id}/proposals/{proposal_id}/accept`: a person turns
/// a pending proposal into a work task, which closes the discussion. The
/// response is the new task.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AcceptProposalRequest {
    /// The ticket as the person edited it; absent, as the agent proposed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub spec: Option<TicketSpec>,
    /// The only agent that may take the work task. Absent, placement picks
    /// any agent: the spec stands on its own, so the discussion's agent has
    /// no edge over another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub assigned_agent_id: Option<AgentId>,
    /// Urgency from -100 to 100. 0 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub priority: Option<i32>,
    /// Commit the work starts from, such as the repository's head now.
    /// Absent, the commit the discussion read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub base_sha: Option<String>,
    /// Issue the work task mirrors, opened beforehand with
    /// `POST /v1/connections/{id}/issues`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub external_link: Option<TaskExternalLinkRequest>,
}

/// Verifies an acceptance: each field present is valid.
pub fn validate_accept_proposal(request: &AcceptProposalRequest) -> Result<(), ValidationError> {
    if let Some(spec) = &request.spec {
        validate_ticket_spec(spec)?;
    }
    if let Some(priority) = request.priority {
        validate_task_priority(priority)?;
    }
    if let Some(sha) = &request.base_sha {
        validate_git_sha(sha)?;
    }
    if let Some(link) = &request.external_link {
        validate_required("external_link.external_id", &link.external_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn spec() -> TicketSpec {
        TicketSpec {
            title: "Retry the clone".into(),
            goal: "The runner gives up on the first network error.".into(),
            acceptance_criteria: vec!["A transient error is retried twice".into()],
            paths: vec!["crates/front-ends/magentos-runner/src/session.rs".into()],
            out_of_scope: vec![],
            open_questions: vec![],
            related_tasks: vec![],
        }
    }

    #[test]
    fn a_kind_reads_back_what_it_stores_and_defaults_to_work() {
        for kind in [
            TaskKind::Work,
            TaskKind::Discussion,
            TaskKind::Test,
            TaskKind::Review,
        ] {
            assert_eq!(TaskKind::parse(kind.as_str()), Some(kind));
            assert_eq!(
                serde_json::to_string(&kind).unwrap(),
                format!("\"{}\"", kind.as_str())
            );
        }
        assert_eq!(TaskKind::parse("chat"), None);
        assert_eq!(TaskKind::default(), TaskKind::Work);
    }

    #[test]
    fn a_status_reads_back_what_it_stores() {
        for status in [
            ProposalStatus::Pending,
            ProposalStatus::Accepted,
            ProposalStatus::Superseded,
            ProposalStatus::Dismissed,
        ] {
            assert_eq!(ProposalStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(ProposalStatus::parse("open"), None);
    }

    #[test]
    fn a_spec_needs_a_title_and_a_goal() {
        assert_eq!(validate_ticket_spec(&spec()), Ok(()));
        let blank_title = TicketSpec {
            title: " ".into(),
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&blank_title),
            Err(ValidationError::Required("title"))
        );
        let no_goal = TicketSpec {
            goal: String::new(),
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&no_goal),
            Err(ValidationError::Required("goal"))
        );
    }

    #[test]
    fn a_spec_title_fits_an_issue_and_its_goal_a_bound() {
        let longest = TicketSpec {
            title: "é".repeat(MAX_TRACKER_TITLE_LENGTH),
            goal: "é".repeat(MAX_SPEC_GOAL_LENGTH),
            ..spec()
        };
        assert_eq!(validate_ticket_spec(&longest), Ok(()));
        let long_title = TicketSpec {
            title: "x".repeat(MAX_TRACKER_TITLE_LENGTH + 1),
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&long_title),
            Err(ValidationError::TooLong {
                field: "title",
                max: MAX_TRACKER_TITLE_LENGTH
            })
        );
        let long_goal = TicketSpec {
            goal: "x".repeat(MAX_SPEC_GOAL_LENGTH + 1),
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&long_goal),
            Err(ValidationError::TooLong {
                field: "goal",
                max: MAX_SPEC_GOAL_LENGTH
            })
        );
    }

    #[test]
    fn a_spec_list_holds_bounded_non_blank_entries() {
        let full = TicketSpec {
            out_of_scope: vec!["x".repeat(MAX_SPEC_ITEM_LENGTH); MAX_SPEC_LIST_ITEMS],
            ..spec()
        };
        assert_eq!(validate_ticket_spec(&full), Ok(()));
        let too_many = TicketSpec {
            out_of_scope: vec!["x".into(); MAX_SPEC_LIST_ITEMS + 1],
            ..spec()
        };
        assert!(matches!(
            validate_ticket_spec(&too_many),
            Err(ValidationError::InvalidTicketSpec(_))
        ));
        let blank = TicketSpec {
            acceptance_criteria: vec!["ok".into(), "  ".into()],
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&blank),
            Err(ValidationError::Required("acceptance_criteria"))
        );
        let long = TicketSpec {
            open_questions: vec!["x".repeat(MAX_SPEC_ITEM_LENGTH + 1)],
            ..spec()
        };
        assert_eq!(
            validate_ticket_spec(&long),
            Err(ValidationError::TooLong {
                field: "open_questions",
                max: MAX_SPEC_ITEM_LENGTH
            })
        );
        let many_tasks = TicketSpec {
            related_tasks: vec![TaskId(Uuid::nil()); MAX_SPEC_LIST_ITEMS + 1],
            ..spec()
        };
        assert!(matches!(
            validate_ticket_spec(&many_tasks),
            Err(ValidationError::InvalidTicketSpec(_))
        ));
    }

    #[test]
    fn a_spec_path_stays_inside_the_repository() {
        for path in ["../etc/passwd", "/abs", "a\\b", ""] {
            let outside = TicketSpec {
                paths: vec![path.into()],
                ..spec()
            };
            assert!(validate_ticket_spec(&outside).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_spec_reads_as_a_markdown_description_without_empty_sections() {
        let related = TaskId(Uuid::nil());
        let described = TicketSpec {
            open_questions: vec![" Two retries or three? ".into()],
            related_tasks: vec![related],
            ..spec()
        }
        .description();
        assert_eq!(
            described,
            format!(
                "The runner gives up on the first network error.\n\n\
                 ## Acceptance criteria\n\n- [ ] A transient error is retried twice\n\n\
                 ## Paths\n\n- `crates/front-ends/magentos-runner/src/session.rs`\n\n\
                 ## Open questions\n\n- Two retries or three?\n\n\
                 ## Related tasks\n\n- {}",
                related.0
            )
        );
        assert!(!described.contains("Out of scope"));
    }

    #[test]
    fn a_spec_refuses_unknown_fields_and_omits_empty_lists() {
        let json = serde_json::to_value(spec()).unwrap();
        assert!(json.get("out_of_scope").is_none());
        assert!(serde_json::from_str::<TicketSpec>(r#"{"title":"t","goal":"g","x":1}"#).is_err());
        let minimal: TicketSpec = serde_json::from_str(r#"{"title":"t","goal":"g"}"#).unwrap();
        assert_eq!(validate_ticket_spec(&minimal), Ok(()));
    }

    #[test]
    fn a_proposal_needs_a_live_epoch_and_a_valid_spec() {
        let request = |lease_epoch, spec| ProposeTicketRequest { lease_epoch, spec };
        assert_eq!(validate_propose_ticket(&request(1, spec())), Ok(()));
        assert_eq!(
            validate_propose_ticket(&request(0, spec())),
            Err(ValidationError::InvalidLeaseEpoch)
        );
        let untitled = TicketSpec {
            title: String::new(),
            ..spec()
        };
        assert_eq!(
            validate_propose_ticket(&request(1, untitled)),
            Err(ValidationError::Required("title"))
        );
    }

    #[test]
    fn an_acceptance_checks_what_it_overrides() {
        assert_eq!(
            validate_accept_proposal(&AcceptProposalRequest::default()),
            Ok(())
        );
        let bad_sha = AcceptProposalRequest {
            base_sha: Some("abc".into()),
            ..AcceptProposalRequest::default()
        };
        assert_eq!(
            validate_accept_proposal(&bad_sha),
            Err(ValidationError::InvalidGitSha)
        );
        let bad_priority = AcceptProposalRequest {
            priority: Some(101),
            ..AcceptProposalRequest::default()
        };
        assert_eq!(
            validate_accept_proposal(&bad_priority),
            Err(ValidationError::InvalidTaskPriority)
        );
        let edited = AcceptProposalRequest {
            spec: Some(TicketSpec {
                goal: " ".into(),
                ..spec()
            }),
            ..AcceptProposalRequest::default()
        };
        assert_eq!(
            validate_accept_proposal(&edited),
            Err(ValidationError::Required("goal"))
        );
        assert!(serde_json::from_str::<AcceptProposalRequest>(r#"{"kind":"work"}"#).is_err());
    }
}
