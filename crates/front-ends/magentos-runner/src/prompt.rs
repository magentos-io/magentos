//! The prompt the model reads: a template with `{{variable}}` placeholders,
//! filled from the claimed task.
//!
//! The variables that hold a whole block (`history`, `checks`, `resume`,
//! `check_failure`) render with their own heading and a trailing blank line,
//! or as nothing, so a template reads well whether they are empty or not.

use std::{collections::BTreeMap, fmt::Write as _};

use magentos_contracts::TaskDetailResponse;
use thiserror::Error;

use crate::config::Check;

/// The prompt used when `.magentos.toml` sets none.
pub const DEFAULT_TEMPLATE: &str = include_str!("default_prompt.md");

/// Every variable a template may use.
pub const VARIABLES: [&str; 12] = [
    "task.id",
    "task.title",
    "task.description",
    "task.priority",
    "task.base_sha",
    "branch",
    "repository.default_ref",
    "external_url",
    "history",
    "checks",
    "resume",
    "check_failure",
];

/// Why a template cannot be rendered.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PromptError {
    /// A placeholder names no variable.
    #[error("unknown prompt variable {{{{{0}}}}}; known: {known}", known = VARIABLES.join(", "))]
    UnknownVariable(String),
    /// A `{{` is never closed.
    #[error("a {{{{ in the prompt template is never closed")]
    Unclosed,
}

/// Checks that `template` uses only known variables.
pub fn validate(template: &str) -> Result<(), PromptError> {
    let sample = VARIABLES
        .iter()
        .map(|name| ((*name).to_owned(), String::new()))
        .collect();
    render(template, &sample).map(|_| ())
}

/// Replaces every `{{name}}` of `template` with its value in `values`.
pub fn render(template: &str, values: &BTreeMap<String, String>) -> Result<String, PromptError> {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").ok_or(PromptError::Unclosed)?;
        let name = after[..end].trim();
        let value = values
            .get(name)
            .ok_or_else(|| PromptError::UnknownVariable(name.to_owned()))?;
        output.push_str(value);
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    Ok(output)
}

/// The values of every variable for one task.
pub fn values(
    task: &TaskDetailResponse,
    branch: &str,
    checks: &[Check],
    resume: Option<&str>,
    check_failure: Option<&str>,
) -> BTreeMap<String, String> {
    let description = if task.task.description.trim().is_empty() {
        "The task has no description: its title is the whole task.".to_owned()
    } else {
        task.task.description.trim().to_owned()
    };
    let mut values = BTreeMap::new();
    let mut set = |name: &str, value: String| {
        values.insert(name.to_owned(), value);
    };
    set("task.id", task.task.id.0.to_string());
    set("task.title", task.task.title.clone());
    set("task.description", description);
    set("task.priority", task.task.priority.to_string());
    set("task.base_sha", task.task.base_sha.clone());
    set("branch", branch.to_owned());
    set(
        "repository.default_ref",
        task.repository.default_ref.clone(),
    );
    set(
        "external_url",
        task.external_link
            .as_ref()
            .and_then(|link| link.url.clone())
            .unwrap_or_default(),
    );
    set("history", history_block(task));
    set("checks", checks_block(checks));
    set(
        "resume",
        resume.map_or_else(String::new, |text| {
            format!("## Earlier work on this task\n\n{text}\n\n")
        }),
    );
    set(
        "check_failure",
        check_failure.map_or_else(String::new, |text| {
            format!(
                "\n## The checks failed\n\nYour last attempt did not pass the checks. Fix the \
                 cause, run them again, and commit. Their output ends with:\n\n```\n{}\n```\n",
                text.trim_end()
            )
        }),
    );
    values
}

fn history_block(task: &TaskDetailResponse) -> String {
    if task.history.is_empty() {
        return String::new();
    }
    let mut block = String::from(
        "## Earlier attempts\n\nEarlier agents proposed these changes. Do not repeat what \
         stopped them.\n\n",
    );
    for attempt in &task.history {
        let _ = write!(
            block,
            "- Attempt under lease {}: change {}",
            attempt.lease_epoch, attempt.status
        );
        if let Some(outcome) = &attempt.outcome {
            let _ = write!(block, " ({outcome})");
        }
        if !attempt.failed_checks.is_empty() {
            let failed = attempt
                .failed_checks
                .iter()
                .map(|check| format!("{} {}", check.name, check.conclusion))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(block, "; failed checks: {failed}");
        }
        for note in &attempt.rejection_notes {
            let _ = write!(block, "; reviewer: {note}");
        }
        block.push('\n');
    }
    block.push('\n');
    block
}

fn checks_block(checks: &[Check]) -> String {
    if checks.is_empty() {
        return String::new();
    }
    let mut block = String::from(
        "## Checks\n\nThe runner runs these in the worktree before proposing your work; run \
         them yourself first:\n\n",
    );
    for check in checks {
        let _ = writeln!(block, "- {}: `{}`", check.name, check.run);
    }
    block.push('\n');
    block
}

/// The text of a fix round: `template` rendered with `values`, plus the check
/// failure at the end when the template has no `{{check_failure}}` of its own.
pub fn with_failure(rendered: String, template: &str, failure_block: &str) -> String {
    if template.contains("check_failure") || failure_block.is_empty() {
        rendered
    } else {
        format!("{rendered}\n{failure_block}")
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{TaskAttemptResponse, TaskDetailResponse};
    use serde_json::json;

    use super::*;
    use crate::config::CommandLine;

    pub(crate) fn task() -> TaskDetailResponse {
        serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "mrn": "mrn:io.magentos:task:00000000-0000-0000-0000-000000000001",
            "repository_id": "00000000-0000-0000-0000-000000000002",
            "title": "Fix login",
            "description": "The login form ignores the password.",
            "priority": 5,
            "base_sha": "a".repeat(40),
            "status": "claimed",
            "version": 2,
            "created_at": "2026-11-18T10:00:00Z",
            "project_id": "00000000-0000-0000-0000-000000000003",
            "owner": null,
            "repository": {
                "id": "00000000-0000-0000-0000-000000000002",
                "git_remote_url": "https://github.com/acme/app.git",
                "default_ref": "refs/heads/main",
                "connection_id": null
            },
            "lease": null,
            "external_link": null
        }))
        .unwrap()
    }

    #[test]
    fn the_default_template_is_valid_and_fills_the_task() {
        let checks = [Check {
            name: "test".to_owned(),
            run: CommandLine::Shell("cargo test".to_owned()),
            timeout: crate::config::Span::seconds(60),
            env: BTreeMap::new(),
            sidecar: None,
        }];
        let values = values(&task(), "magentos/x-e1", &checks, None, None);

        let prompt = render(DEFAULT_TEMPLATE, &values).unwrap();

        assert!(prompt.starts_with("# Task: Fix login\n"));
        assert!(prompt.contains("The login form ignores the password."));
        assert!(prompt.contains("branch `magentos/x-e1`"));
        assert!(prompt.contains("- test: `cargo test`"));
        assert!(!prompt.contains("{{"));
        assert!(!prompt.contains("Earlier attempts"));
        assert!(!prompt.contains("checks failed"));
    }

    #[test]
    fn history_and_failures_render_as_blocks() {
        let mut task = task();
        task.history.push(
            serde_json::from_value::<TaskAttemptResponse>(json!({
                "change_id": "00000000-0000-0000-0000-000000000009",
                "lease_epoch": 1,
                "agent_model": null,
                "branch": "magentos/x-e1",
                "result_sha": "b".repeat(40),
                "status": "rejected",
                "created_at": "2026-11-18T10:00:00Z",
                "outcome": null,
                "failed_checks": [{"name": "ci", "conclusion": "failure"}],
                "rejection_notes": ["breaks the API"]
            }))
            .unwrap(),
        );
        let values = values(
            &task,
            "b",
            &[],
            Some("Continue from c0ffee."),
            Some("error[E0308]"),
        );

        let prompt = render(DEFAULT_TEMPLATE, &values).unwrap();

        assert!(prompt.contains(
            "- Attempt under lease 1: change rejected; failed checks: ci failure; reviewer: \
             breaks the API"
        ));
        assert!(prompt.contains("## Earlier work on this task\n\nContinue from c0ffee."));
        assert!(prompt.contains("```\nerror[E0308]\n```"));
    }

    #[test]
    fn unknown_and_unclosed_placeholders_are_refused() {
        assert_eq!(validate("{{ task.title }} on {{branch}}"), Ok(()));
        assert_eq!(
            validate("{{task.name}}"),
            Err(PromptError::UnknownVariable("task.name".to_owned()))
        );
        assert_eq!(validate("{{task.title"), Err(PromptError::Unclosed));
    }

    #[test]
    fn a_template_without_the_failure_gets_it_appended() {
        assert_eq!(with_failure("x".into(), "{{task.title}}", "F"), "x\nF");
        assert_eq!(with_failure("x".into(), "{{check_failure}}", "F"), "x");
        assert_eq!(with_failure("x".into(), "y", ""), "x");
    }
}
