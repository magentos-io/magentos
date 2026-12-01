//! Resource tag contracts and validation.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{AgentId, ProjectId, RepositoryId, ResourceKind, TaskId, ValidationError};

const MAX_TAG_KEY_LENGTH: usize = 63;
const MAX_TAG_VALUE_LENGTH: usize = 255;

/// Resource that can carry tags.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TagTarget {
    /// A tagged project.
    Project(ProjectId),
    /// A tagged repository.
    Repository(RepositoryId),
    /// A tagged task.
    Task(TaskId),
    /// A tagged agent: its `io.magentos.agent.<kind>.<name>` tags say what it
    /// offers the tasks that require it.
    Agent(AgentId),
}

impl TagTarget {
    /// Builds a target, rejecting resource kinds that cannot carry tags.
    pub fn new(resource: ResourceKind, id: Uuid) -> Result<Self, ValidationError> {
        match resource {
            ResourceKind::Project => Ok(Self::Project(ProjectId(id))),
            ResourceKind::Repository => Ok(Self::Repository(RepositoryId(id))),
            ResourceKind::Task => Ok(Self::Task(TaskId(id))),
            ResourceKind::Agent => Ok(Self::Agent(AgentId(id))),
            _ => Err(ValidationError::ResourceNotTaggable),
        }
    }

    /// Returns the resource kind of the target.
    pub fn resource(self) -> ResourceKind {
        match self {
            Self::Project(_) => ResourceKind::Project,
            Self::Repository(_) => ResourceKind::Repository,
            Self::Task(_) => ResourceKind::Task,
            Self::Agent(_) => ResourceKind::Agent,
        }
    }

    /// Returns the stable identity of the target.
    pub fn id(self) -> Uuid {
        match self {
            Self::Project(id) => id.0,
            Self::Repository(id) => id.0,
            Self::Task(id) => id.0,
            Self::Agent(id) => id.0,
        }
    }
}

/// Validated tag key, safe to use as a URL path segment.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TagKey(String);

impl TagKey {
    /// Validates and builds a tag key.
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();
        let valid = value.len() <= MAX_TAG_KEY_LENGTH
            && value
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && value.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
            });
        if !valid {
            return Err(ValidationError::InvalidTagKey);
        }
        Ok(Self(value))
    }

    /// Returns the key text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Verifies that a tag value is short, single-line text; it may be empty.
pub fn validate_tag_value(value: &str) -> Result<(), ValidationError> {
    if value.chars().count() > MAX_TAG_VALUE_LENGTH || value.chars().any(char::is_control) {
        return Err(ValidationError::InvalidTagValue);
    }

    Ok(())
}

/// Match on a tag key and, optionally, its exact value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagSelector {
    /// Key the resource must carry.
    pub key: TagKey,
    /// Exact value required; `None` matches any value.
    pub value: Option<String>,
}

impl TagSelector {
    /// Parses the `key` or `key=value` selector syntax.
    pub fn parse(selector: &str) -> Result<Self, ValidationError> {
        let (key, value) = match selector.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (selector, None),
        };
        if let Some(value) = value {
            validate_tag_value(value)?;
        }
        Ok(Self {
            key: TagKey::new(key)?,
            value: value.map(str::to_owned),
        })
    }
}

/// Request for setting a tag's value.
#[derive(Debug, Default, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SetTagRequest {
    /// Tag value; omit for a bare tag.
    #[serde(default)]
    pub value: String,
}

/// Persisted tag returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TagResponse {
    /// Tag key, unique on its resource.
    pub key: TagKey,
    /// Tag value, empty for a bare tag.
    pub value: String,
    /// Server-assigned time the key was first set.
    pub created_at: DateTime<Utc>,
}

/// Tags on one resource, ordered by key.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListTagsResponse {
    /// Tags on the resource.
    pub tags: Vec<TagResponse>,
}

#[cfg(test)]
mod tests {
    use super::{TagKey, TagSelector, TagTarget, validate_tag_value};
    use crate::{ResourceKind, ValidationError};

    #[test]
    fn tag_keys_are_lower_case_path_safe_identifiers() {
        for key in ["team", "a", "0day", "cost.center", "owner_team", "tier-1"] {
            assert!(TagKey::new(key).is_ok(), "{key}");
        }
        let too_long = "a".repeat(64);
        for key in ["", "Team", "-team", ".team", "a/b", "a b", "a=b", &too_long] {
            assert_eq!(
                TagKey::new(key),
                Err(ValidationError::InvalidTagKey),
                "{key}"
            );
        }
    }

    #[test]
    fn tag_values_are_short_single_line_text() {
        assert!(validate_tag_value("").is_ok());
        assert!(validate_tag_value(&"é".repeat(255)).is_ok());
        assert_eq!(
            validate_tag_value(&"a".repeat(256)),
            Err(ValidationError::InvalidTagValue)
        );
        assert_eq!(
            validate_tag_value("two\nlines"),
            Err(ValidationError::InvalidTagValue)
        );
    }

    #[test]
    fn tag_selectors_parse_a_key_and_an_optional_value() {
        let bare = TagSelector::parse("team").unwrap();
        assert_eq!(bare.key.as_str(), "team");
        assert_eq!(bare.value, None);

        let exact = TagSelector::parse("team=a=b").unwrap();
        assert_eq!(exact.key.as_str(), "team");
        assert_eq!(exact.value.as_deref(), Some("a=b"));

        assert_eq!(
            TagSelector::parse("team=").unwrap().value.as_deref(),
            Some("")
        );
        assert_eq!(
            TagSelector::parse("=x"),
            Err(ValidationError::InvalidTagKey)
        );
    }

    #[test]
    fn only_projects_repositories_tasks_and_agents_are_taggable() {
        let id = uuid::Uuid::nil();
        for resource in [
            ResourceKind::Project,
            ResourceKind::Repository,
            ResourceKind::Task,
            ResourceKind::Agent,
        ] {
            assert_eq!(TagTarget::new(resource, id).unwrap().resource(), resource);
        }
        for resource in [
            ResourceKind::Organization,
            ResourceKind::User,
            ResourceKind::Connection,
            ResourceKind::Group,
        ] {
            assert_eq!(
                TagTarget::new(resource, id),
                Err(ValidationError::ResourceNotTaggable)
            );
        }
    }
}
