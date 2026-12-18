//! Skills: named instructions (a `SKILL.md`) that an organisation keeps, and
//! that agents receive when they work.
//!
//! A skill belongs to an organisation and is assigned to projects,
//! repositories, or agents. It starts as a **draft**, whether written by hand
//! or imported from a Git repository, and only an operator approves it; the
//! runner receives approved skills only. Content is plain text: the runner
//! writes `SKILL.md` and never runs anything in it.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ConnectionId, OrganizationId, TaskId, UserId, ValidationError};

/// The longest skill name.
pub const MAX_SKILL_NAME_LENGTH: usize = 64;
/// The longest description, in characters.
pub const MAX_SKILL_DESCRIPTION_LENGTH: usize = 1024;
/// The largest `SKILL.md`, in bytes.
pub const MAX_SKILL_BODY_BYTES: usize = 64 * 1024;
/// Most skills an agent receives for one task.
pub const MAX_TASK_SKILLS: usize = 50;

/// Event queued when the control plane hands a task's skills to its runner.
pub const SKILL_DELIVERED: &str = "io.magentos.skill.delivered.v1";

/// What a skill is assigned to, from the widest to the most specific.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SkillScope {
    /// Every task of a project.
    Project,
    /// Every task of a repository.
    Repository,
    /// Every task one agent works on.
    Agent,
}

impl SkillScope {
    /// Its name in the database and in routes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Repository => "repository",
            Self::Agent => "agent",
        }
    }
}

/// Whether the runner may receive a skill.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SkillStatus {
    /// Written or imported, and not yet approved.
    Draft,
    /// An operator read it and approved it.
    Approved,
}

impl SkillStatus {
    /// Its name in the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
        }
    }
}

/// Where an imported skill came from, pinned to a commit.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillSource {
    /// The repository as `owner/name`.
    pub repository: String,
    /// The path of the skill's directory in it; empty for the root.
    pub path: String,
    /// The commit it was read at.
    pub commit_sha: String,
    /// Where a person finds it.
    pub url: String,
}

/// A skill as the API reports it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillResponse {
    /// Its identifier.
    pub id: Uuid,
    /// The organisation.
    pub organization_id: OrganizationId,
    /// Its name, unique in the organisation; the folder an agent finds it in.
    pub name: String,
    /// What it is for, as its `SKILL.md` front matter says.
    pub description: String,
    /// The `SKILL.md`, in full.
    pub body: String,
    /// Grows with every change of content.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// Draft or approved.
    pub status: SkillStatus,
    /// Where it was imported from, when it was.
    pub source: Option<SkillSource>,
    /// Who approved it, when it is approved.
    pub approved_by: Option<UserId>,
    /// When it was created.
    pub created_at: DateTime<Utc>,
    /// When it last changed.
    pub updated_at: DateTime<Utc>,
}

/// A page of skills.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListSkillsResponse {
    /// The skills, by name.
    pub skills: Vec<SkillResponse>,
}

/// `POST /v1/organizations/{id}/skills`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateSkillRequest {
    /// The name.
    pub name: String,
    /// The `SKILL.md`.
    pub body: String,
}

/// `PUT /v1/skills/{id}`: replaces the body; the skill is a draft again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UpdateSkillRequest {
    /// The new `SKILL.md`.
    pub body: String,
}

/// `POST /v1/organizations/{id}/skills/import`: reads a skill from a
/// repository on a Git host, at the commit the ref points to now.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ImportSkillRequest {
    /// The connection that reaches the host.
    pub connection_id: ConnectionId,
    /// The repository as `owner/name`.
    pub repository: String,
    /// The skill's directory in it; empty when `SKILL.md` is at the root.
    #[serde(default)]
    pub path: String,
    /// The branch or tag; the default branch when absent.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// The name to give it; the directory's name when absent.
    #[serde(default)]
    pub name: Option<String>,
}

/// What assigning a skill names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillAssignment {
    /// What it is assigned to.
    pub scope: SkillScope,
    /// The project, repository, or agent.
    pub scope_id: Uuid,
}

/// The assignments of a skill.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListSkillAssignmentsResponse {
    /// The assignments.
    pub assignments: Vec<SkillAssignment>,
}

/// One finding of the scan every skill goes through before an operator
/// approves it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillFinding {
    /// `block` keeps a skill from being approved; `warn` is for a person to
    /// weigh.
    pub severity: String,
    /// What was found.
    pub message: String,
    /// The line, from 1, when the finding has one.
    pub line: Option<u32>,
}

/// `GET /v1/skills/{id}/scan`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillScanResponse {
    /// The findings.
    pub findings: Vec<SkillFinding>,
}

/// Query of `GET /v1/tasks/{id}/skills`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskSkillsQuery {
    /// The lease the caller holds.
    pub lease_epoch: i64,
}

/// A skill as the runner receives it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskSkill {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: i32,
    /// SHA-256 of the body, in hex.
    pub content_hash: String,
    /// The `SKILL.md`.
    pub body: String,
    /// The widest scope it was assigned at that won the name.
    pub scope: SkillScope,
}

/// The skills a task's agent receives.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskSkillsResponse {
    /// By name.
    pub skills: Vec<TaskSkill>,
}

/// Payload of [`SKILL_DELIVERED`]: names, versions, and hashes, never a body.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SkillDelivered {
    /// The task.
    pub task_id: TaskId,
    /// The lease the runner holds.
    pub lease_epoch: i64,
    /// What was handed over.
    pub skills: Vec<DeliveredSkill>,
}

/// One skill of a delivery.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeliveredSkill {
    /// The skill.
    pub skill_id: Uuid,
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: i32,
    /// The scope it won at.
    pub scope: SkillScope,
}

/// Verifies a skill name: lowercase letters, digits, and single hyphens,
/// starting with a letter, as the folder an agent finds it in.
pub fn validate_skill_name(name: &str) -> Result<(), ValidationError> {
    validate_inventory_name("skill", name).map_err(ValidationError::InvalidSkill)
}

/// The rule of every name of the Inventory (skills, instructions): 1 to 64
/// lowercase letters, digits, and single hyphens, starting with a letter.
pub(crate) fn validate_inventory_name(kind: &str, name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_SKILL_NAME_LENGTH {
        return Err(format!("a {kind} name is 1 to 64 characters"));
    }
    let mut previous_hyphen = true; // so a leading hyphen fails too
    for (index, character) in name.chars().enumerate() {
        match character {
            'a'..='z' => previous_hyphen = false,
            '0'..='9' if index > 0 => previous_hyphen = false,
            '-' if !previous_hyphen => previous_hyphen = true,
            _ => {
                return Err(format!(
                    "a {kind} name is lowercase letters, digits, and single hyphens, starting with a letter"
                ));
            }
        }
    }
    if previous_hyphen {
        return Err(format!("a {kind} name does not end with a hyphen"));
    }
    Ok(())
}

/// Verifies a `SKILL.md`: not empty, within the size limit, and with the
/// front matter of a skill (`name` and `description`).
pub fn validate_skill_body(body: &str) -> Result<(), ValidationError> {
    let bad = |message: String| Err(ValidationError::InvalidSkill(message));
    if body.trim().is_empty() {
        return bad("a skill's body must not be empty".to_owned());
    }
    if body.len() > MAX_SKILL_BODY_BYTES {
        return bad(format!("a skill is at most {MAX_SKILL_BODY_BYTES} bytes"));
    }
    if body.contains('\0') {
        return bad("a skill is text".to_owned());
    }
    let front = front_matter(body).ok_or_else(|| {
        ValidationError::InvalidSkill("a skill starts with `---` front matter".to_owned())
    })?;
    for key in ["name", "description"] {
        if front_matter_value(front, key).is_none_or(|value| value.is_empty()) {
            return bad(format!("the front matter needs a `{key}`"));
        }
    }
    let description = description_of(body);
    if description.chars().count() > MAX_SKILL_DESCRIPTION_LENGTH {
        return bad(format!(
            "the description is at most {MAX_SKILL_DESCRIPTION_LENGTH} characters"
        ));
    }
    Ok(())
}

/// The front matter between the first two `---` lines.
fn front_matter(body: &str) -> Option<&str> {
    let rest = body.strip_prefix("---")?.strip_prefix(['\n', '\r'])?;
    let end = rest.find("\n---")?;
    Some(&rest[..end])
}

/// The value of a top-level `key:` of the front matter, unquoted.
fn front_matter_value<'a>(front: &'a str, key: &str) -> Option<&'a str> {
    front.lines().find_map(|line| {
        let value = line.strip_prefix(key)?.strip_prefix(':')?.trim();
        Some(value.trim_matches(['"', '\'']))
    })
}

/// The description the front matter of `body` holds, or empty.
pub fn description_of(body: &str) -> String {
    front_matter(body)
        .and_then(|front| front_matter_value(front, "description"))
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "---\nname: review\ndescription: How to review a change.\n---\n# Review\n";

    #[test]
    fn names_are_folder_safe() {
        for name in ["review", "pr-review", "a1", "x-1-y"] {
            assert!(validate_skill_name(name).is_ok(), "{name}");
        }
        for name in [
            "",
            "Review",
            "-a",
            "a-",
            "a--b",
            "1a",
            "a b",
            "a/b",
            "../a",
            &"a".repeat(65),
        ] {
            assert!(validate_skill_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn a_body_needs_front_matter_and_stays_small() {
        assert!(validate_skill_body(GOOD).is_ok());
        assert_eq!(description_of(GOOD), "How to review a change.");
        assert!(validate_skill_body("# no front matter").is_err());
        assert!(validate_skill_body("---\nname: a\n---\nbody").is_err());
        assert!(
            validate_skill_body(&format!("{GOOD}{}", "x".repeat(MAX_SKILL_BODY_BYTES))).is_err()
        );
        assert!(validate_skill_body("   ").is_err());
    }
}
