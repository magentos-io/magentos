//! Instructions: named blocks of the system prompt that an organisation keeps
//! and that the agent **always** receives, at the head of its prompt (a skill,
//! by contrast, is a file the agent reads when it needs it).
//!
//! An instruction belongs to an organisation and is assigned to the
//! organisation itself, a project, a repository, or an agent. Its name is not
//! unique in the organisation: a block of the same name assigned lower down
//! replaces the one above it, unless the organisation's assignment is
//! **locked**. Like a skill, it starts as a draft and only an operator
//! approves it; a changed body is a draft again.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{OrganizationId, TaskId, UserId, ValidationError, skills::validate_inventory_name};

/// The largest instruction body, in bytes.
pub const MAX_INSTRUCTION_BODY_BYTES: usize = 16 * 1024;
/// The longest description, in characters.
pub const MAX_INSTRUCTION_DESCRIPTION_LENGTH: usize = 1024;
/// Most blocks a task receives.
pub const MAX_TASK_INSTRUCTIONS: usize = 32;
/// Largest preamble a task receives, headings included, in bytes.
pub const MAX_TASK_INSTRUCTIONS_BYTES: usize = 32 * 1024;

/// Event queued when the control plane hands a task's instructions to its runner.
pub const INSTRUCTIONS_DELIVERED: &str = "io.magentos.instruction.delivered.v1";

/// What an instruction is assigned to, from the widest to the most specific:
/// the derived order is the order of resolution.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum InstructionScope {
    /// Every task of an organisation.
    Organization,
    /// Every task of a project.
    Project,
    /// Every task of a repository.
    Repository,
    /// Every task one agent works on.
    Agent,
}

impl InstructionScope {
    /// Its name in the database and in routes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Project => "project",
            Self::Repository => "repository",
            Self::Agent => "agent",
        }
    }

    /// The scope named `name` in the database, if any.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "organization" => Some(Self::Organization),
            "project" => Some(Self::Project),
            "repository" => Some(Self::Repository),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

/// Whether the runner may receive an instruction.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum InstructionStatus {
    /// Written, and not yet approved.
    Draft,
    /// An operator read it and approved it.
    Approved,
}

impl InstructionStatus {
    /// Its name in the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
        }
    }
}

/// An instruction as the API reports it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InstructionResponse {
    /// Its identifier.
    pub id: Uuid,
    /// The organisation.
    pub organization_id: OrganizationId,
    /// Its name, the heading of its block; never changes.
    pub name: String,
    /// What it is for, for people.
    pub description: String,
    /// The block's Markdown.
    pub body: String,
    /// Grows with every change of body.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// Draft or approved.
    pub status: InstructionStatus,
    /// Who approved it, when it is approved.
    pub approved_by: Option<UserId>,
    /// When it was created.
    pub created_at: DateTime<Utc>,
    /// When it last changed.
    pub updated_at: DateTime<Utc>,
}

/// An organisation's instructions.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListInstructionsResponse {
    /// By name, then by creation.
    pub instructions: Vec<InstructionResponse>,
}

/// `POST /v1/organizations/{id}/instructions`: plain Markdown, no front matter.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateInstructionRequest {
    /// The name, the heading of the block.
    pub name: String,
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// The block's Markdown.
    pub body: String,
}

/// `PUT /v1/instructions/{id}`: the name never changes (each assignment copies
/// it); a different body is a new version and a draft.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UpdateInstructionRequest {
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// The block's Markdown.
    pub body: String,
}

/// `POST /v1/instructions/{id}/approve`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ApproveInstructionRequest {
    /// The hash of the body the operator read.
    pub content_hash: String,
}

/// What assigning an instruction names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InstructionAssignment {
    /// What it is assigned to.
    pub scope: InstructionScope,
    /// The organisation (the instruction's own), project, repository, or agent.
    pub scope_id: Uuid,
    /// Whether no lower block of the same name may replace it; only at the
    /// organisation.
    #[serde(default)]
    pub locked: bool,
}

/// The assignments of an instruction.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListInstructionAssignmentsResponse {
    /// The assignments.
    pub assignments: Vec<InstructionAssignment>,
}

/// Query of `GET /v1/tasks/{id}/instructions`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskInstructionsQuery {
    /// The lease the caller holds.
    pub lease_epoch: i64,
}

/// An instruction as the runner receives it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskInstruction {
    /// The instruction.
    pub instruction_id: Uuid,
    /// Its name, the heading of its block.
    pub name: String,
    /// Its version.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// The block's Markdown.
    pub body: String,
    /// The scope it won the name at.
    pub scope: InstructionScope,
    /// The organisation, project, repository, or agent.
    pub scope_id: Uuid,
    /// Whether it is locked at the organisation.
    pub locked: bool,
}

/// The instructions a task's agent receives.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskInstructionsResponse {
    /// In the order of delivery: the organisation's winners by name, then the
    /// others by name.
    pub instructions: Vec<TaskInstruction>,
    /// Size of the rendered preamble, in bytes.
    pub rendered_bytes: u32,
}

/// Payload of [`INSTRUCTIONS_DELIVERED`]: names, versions, and hashes, never text.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InstructionsDelivered {
    /// The task.
    pub task_id: TaskId,
    /// The lease the runner holds.
    pub lease_epoch: i64,
    /// What was handed over, in the order of delivery.
    pub instructions: Vec<DeliveredInstruction>,
}

/// One instruction of a delivery.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeliveredInstruction {
    /// The instruction.
    pub instruction_id: Uuid,
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// The scope it won at.
    pub scope: InstructionScope,
    /// The organisation, project, repository, or agent.
    pub scope_id: Uuid,
}

/// Query of `GET /v1/instructions/effective`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ScopeInstructionsQuery {
    /// The kind of node.
    pub scope: InstructionScope,
    /// The node.
    pub scope_id: Uuid,
}

/// `GET /v1/instructions/effective?scope=&scope_id=`: what a node's tasks
/// receive. An agent's view leaves out repositories, which depend on the task.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ScopeInstructionsResponse {
    /// In the order of delivery.
    pub entries: Vec<ScopeInstruction>,
    /// Size of the rendered preamble, in bytes.
    pub rendered_bytes: u32,
    /// The most a task receives, in bytes.
    pub limit_bytes: u32,
}

/// Where a block of a scope's view comes from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum InstructionOrigin {
    /// Assigned to this node.
    DefinedHere,
    /// Assigned to a node above it.
    Inherited,
}

/// One block of a scope's view.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ScopeInstruction {
    /// The instruction.
    pub instruction_id: Uuid,
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// The scope it wins at.
    pub scope: InstructionScope,
    /// The node it is assigned to.
    pub scope_id: Uuid,
    /// Here or above.
    pub origin: InstructionOrigin,
    /// The block of the same name it replaces, assigned above it.
    pub replaces: Option<InstructionRef>,
    /// Whether it is locked at the organisation.
    pub locked: bool,
}

/// A block another one replaces.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InstructionRef {
    /// The instruction.
    pub instruction_id: Uuid,
    /// Its version.
    pub version: i32,
    /// The scope it is assigned at.
    pub scope: InstructionScope,
    /// The node.
    pub scope_id: Uuid,
}

/// Verifies an instruction name, which is the heading of its block: the rule
/// of skill names.
pub fn validate_instruction_name(name: &str) -> Result<(), ValidationError> {
    validate_inventory_name("instruction", name).map_err(ValidationError::InvalidInstruction)
}

/// Verifies an instruction body: text, not empty, and at most
/// [`MAX_INSTRUCTION_BODY_BYTES`].
pub fn validate_instruction_body(body: &str) -> Result<(), ValidationError> {
    let bad = |message: String| Err(ValidationError::InvalidInstruction(message));
    if body.trim().is_empty() {
        return bad("an instruction's body must not be empty".to_owned());
    }
    if body.len() > MAX_INSTRUCTION_BODY_BYTES {
        return bad(format!(
            "an instruction is at most {MAX_INSTRUCTION_BODY_BYTES} bytes"
        ));
    }
    if body.contains('\0') {
        return bad("an instruction is text".to_owned());
    }
    Ok(())
}

/// Verifies an instruction description.
pub fn validate_instruction_description(description: &str) -> Result<(), ValidationError> {
    if description.chars().count() > MAX_INSTRUCTION_DESCRIPTION_LENGTH {
        return Err(ValidationError::InvalidInstruction(format!(
            "the description is at most {MAX_INSTRUCTION_DESCRIPTION_LENGTH} characters"
        )));
    }
    Ok(())
}

/// Verifies an assignment: only the organisation's may be locked.
pub fn validate_instruction_assignment(
    assignment: &InstructionAssignment,
) -> Result<(), ValidationError> {
    if assignment.locked && assignment.scope != InstructionScope::Organization {
        return Err(ValidationError::InvalidInstruction(
            "only an organisation's assignment may be locked".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_only_at_the_organization() {
        let assignment = |scope, locked| InstructionAssignment {
            scope,
            scope_id: Uuid::nil(),
            locked,
        };
        assert!(
            validate_instruction_assignment(&assignment(InstructionScope::Organization, true))
                .is_ok()
        );
        for scope in [
            InstructionScope::Project,
            InstructionScope::Repository,
            InstructionScope::Agent,
        ] {
            assert!(validate_instruction_assignment(&assignment(scope, false)).is_ok());
            assert!(validate_instruction_assignment(&assignment(scope, true)).is_err());
        }
    }

    #[test]
    fn names_follow_the_rule_of_skills() {
        for name in ["style", "pr-review", "a1", "x-1-y"] {
            assert!(validate_instruction_name(name).is_ok(), "{name}");
        }
        for name in [
            "",
            "Style",
            "-a",
            "a-",
            "a--b",
            "1a",
            "a b",
            &"a".repeat(65),
        ] {
            let error = validate_instruction_name(name).unwrap_err();
            assert!(
                matches!(error, ValidationError::InvalidInstruction(_)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_body_is_text_not_empty_and_small() {
        assert!(validate_instruction_body("Write tests first.").is_ok());
        assert!(validate_instruction_body("").is_err());
        assert!(validate_instruction_body("  \n ").is_err());
        assert!(validate_instruction_body("a\0b").is_err());
        assert!(validate_instruction_body(&"x".repeat(MAX_INSTRUCTION_BODY_BYTES)).is_ok());
        assert!(validate_instruction_body(&"x".repeat(MAX_INSTRUCTION_BODY_BYTES + 1)).is_err());
    }

    #[test]
    fn scopes_order_from_the_widest() {
        assert!(InstructionScope::Organization < InstructionScope::Project);
        assert!(InstructionScope::Project < InstructionScope::Repository);
        assert!(InstructionScope::Repository < InstructionScope::Agent);
        for scope in [
            InstructionScope::Organization,
            InstructionScope::Project,
            InstructionScope::Repository,
            InstructionScope::Agent,
        ] {
            assert_eq!(InstructionScope::parse(scope.as_str()), Some(scope));
        }
    }
}
