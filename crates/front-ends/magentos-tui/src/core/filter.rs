//! The task filter the operator types: words, `status:`, and `tag:`.
//!
//! `status:` and `tag:` narrow what the API returns, so they hold across
//! pages; the words narrow the loaded tasks by title, state, or ID prefix.

use magentos_contracts::{TagSelector, TaskListItem};
use magentos_domain::TaskStatus;

/// A parsed filter.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Filter {
    /// What the operator typed, to edit it again.
    pub raw: String,
    /// Only tasks in this state.
    pub status: Option<String>,
    /// Only tasks with this `key` or `key=value` tag.
    pub tag: Option<String>,
    /// Words each task must contain, in lower case.
    pub words: Vec<String>,
}

impl Filter {
    /// Reads a filter such as `status:failed tag:team=payments login`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut filter = Self {
            raw: raw.trim().to_owned(),
            ..Self::default()
        };
        for word in raw.split_whitespace() {
            if let Some(status) = word
                .strip_prefix("status:")
                .or_else(|| word.strip_prefix("state:"))
            {
                let status = TaskStatus::parse(status).map_err(|error| error.to_string())?;
                filter.status = Some(status.as_str().to_owned());
            } else if let Some(tag) = word.strip_prefix("tag:") {
                TagSelector::parse(tag).map_err(|error| format!("not a tag: {error}"))?;
                filter.tag = Some(tag.to_owned());
            } else {
                filter.words.push(word.to_lowercase());
            }
        }
        Ok(filter)
    }

    /// Whether a loaded task contains every word.
    pub fn matches(&self, item: &TaskListItem) -> bool {
        let title = item.task.title.to_lowercase();
        let id = item.task.id.0.to_string();
        self.words.iter().all(|word| {
            title.contains(word) || item.task.status.contains(word) || id.starts_with(word)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Filter;
    use crate::core::fixtures::task;

    #[test]
    fn a_filter_splits_into_what_the_api_narrows_and_words() {
        let filter = Filter::parse("  status:failed tag:team=payments Login  ").unwrap();

        assert_eq!(filter.raw, "status:failed tag:team=payments Login");
        assert_eq!(filter.status.as_deref(), Some("failed"));
        assert_eq!(filter.tag.as_deref(), Some("team=payments"));
        assert_eq!(filter.words, ["login"]);
        assert!(filter.matches(&task("Fix the login redirect", "failed", None)));
        assert!(!filter.matches(&task("Bump TLS", "failed", None)));
    }

    #[test]
    fn an_unknown_state_or_a_malformed_tag_is_refused() {
        assert!(Filter::parse("status:sleeping").is_err());
        assert!(Filter::parse("tag:Bad").is_err());
        assert_eq!(Filter::parse("").unwrap(), Filter::default());
    }
}
