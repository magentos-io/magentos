//! A person's preferences: defaults for the console and the CLI, kept as a
//! versioned document (kind `preferences`) at the user scope.
//!
//! Preferences choose among what a person may already do: which flow to start
//! with, which repository to work in, what to be told about. They grant
//! nothing and limit nothing, so there is nothing for a narrower scope to
//! narrow.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::versioning::Rules;

/// What a person wants to hear about.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Notifications {
    /// A flow waits for this person to approve a step.
    #[serde(default)]
    pub on_approval: bool,
    /// A feature brief has a decision for this person.
    #[serde(default)]
    pub on_decision: bool,
    /// An agent proposed a split of a task this person owns.
    #[serde(default)]
    pub on_split_proposal: bool,
}

/// A person's defaults.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    /// The flow a new task starts with, by name.
    #[serde(default)]
    pub default_flow: Option<String>,
    /// The repository a new task is made in.
    #[serde(default)]
    pub default_repository_id: Option<uuid::Uuid>,
    /// What to be told about.
    #[serde(default)]
    pub notify: Notifications,
}

/// The rules of the `preferences` kind.
pub struct PreferencesRules;

impl Rules for PreferencesRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let preferences: Preferences =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        if let Some(flow) = &preferences.default_flow
            && (flow.trim().is_empty() || flow.chars().count() > 100)
        {
            return Err("the default flow is a name of at most 100 characters".to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn known_keys_pass_and_unknown_ones_do_not() {
        assert!(
            PreferencesRules
                .validate(&json!({"default_flow": "ship", "notify": {"on_approval": true}}))
                .is_ok()
        );
        assert!(PreferencesRules.validate(&json!({})).is_ok());
        assert!(PreferencesRules.validate(&json!({"limits": {}})).is_err());
        assert!(
            PreferencesRules
                .validate(&json!({"default_flow": "  "}))
                .is_err()
        );
    }
}
