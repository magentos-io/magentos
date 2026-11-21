//! What the server tells a model besides the answer itself: the working loop,
//! the next call after each mutation, and what to do about each error.
//!
//! A small model does not re-read instructions between calls. Putting the next
//! step in the result, and the fix in the error, keeps it on the loop.

use chrono::{DateTime, Utc};
use magentos_client::ApiError;
use rmcp::model::{GetPromptResult, Prompt, PromptMessage, Role};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Name of the MCP prompt that carries [`WORKFLOW`].
pub const WORKFLOW_PROMPT: &str = "magentos_workflow";

/// How long to wait before asking `task_next` again when no task was
/// eligible: long enough not to poll the API in a loop.
const WAIT_FOR_WORK_SECONDS: u32 = 30;

/// The working loop. It is the server's instructions and the text of the
/// [`WORKFLOW_PROMPT`] prompt, so a harness that serves either one gives the
/// model the same words.
pub const WORKFLOW: &str = "\
Magentos coordinates coding tasks between agents. Work on a task only while you hold its lease:
1. task_next claims the best ready task for you; or find one with task_list (status \"ready\") \
or task_get and task_claim it. Keep the returned lease_epoch, an integer: every later call on that task needs it.
2. While you work, call task_renew before renew_before (the result's `next` repeats it). A lease \
that lapses is lost: renew, never assume.
3. Push your result commit to branch magentos/<task_id>-e<lease_epoch> (the only one the \
Magentos Git remote accepts), then change_propose it with the same lease_epoch. Or task_release \
the task if you give up.
Every mutation returns an idempotency_key. If a call fails with retryable: true or its outcome \
is unknown, retry it with that same idempotency_key: a repeat returns the original outcome \
instead of acting twice. Never retry with a new key after an uncertain change_propose: use \
change_list to find the change you already created.
A mutation's result carries `next`, the call to make after it. An error carries `field`, \
`expected`, and `received` when an argument is wrong, and a `hint` saying what to do. Arguments \
are never converted: send numbers as numbers, ids as UUID strings.";

/// The prompt that serves [`WORKFLOW`] to harnesses that list prompts.
pub fn workflow_prompt() -> Prompt {
    Prompt::new(
        WORKFLOW_PROMPT,
        Some("How to claim, renew, propose, and release a Magentos task."),
        None,
    )
}

/// The body of the [`WORKFLOW_PROMPT`] prompt.
pub fn workflow_prompt_text() -> GetPromptResult {
    GetPromptResult::new(vec![PromptMessage::new_text(Role::User, WORKFLOW)])
        .with_description("The Magentos working loop")
}

/// The call to make after a mutation succeeds.
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
pub struct Next {
    /// Tool to call.
    pub tool: String,
    /// Its arguments, ready to send; add `requested_lease_seconds` or
    /// `idempotency_key` if you need them.
    pub arguments: Value,
    /// Latest instant to make the call, when it is time-bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<DateTime<Utc>>,
    /// Seconds to wait before making the call, when calling now is useless.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seconds: Option<u32>,
    /// Tool to call once the work is pushed, when this one only keeps the lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<String>,
}

impl Next {
    /// Keep the lease alive until the work is done: renew before `before`,
    /// then propose.
    pub fn renew(task_id: impl Serialize, lease_epoch: i64, before: Option<DateTime<Utc>>) -> Self {
        Self {
            tool: "task_renew".to_owned(),
            arguments: json!({"task_id": task_id, "lease_epoch": lease_epoch}),
            before,
            after_seconds: None,
            then: Some("change_propose".to_owned()),
        }
    }

    /// No task is eligible now: wait `after_seconds`, then ask again.
    pub fn wait_then_retry() -> Self {
        Self {
            tool: "task_next".to_owned(),
            arguments: json!({}),
            before: None,
            after_seconds: Some(WAIT_FOR_WORK_SECONDS),
            then: None,
        }
    }

    /// Look for other work.
    pub fn find_work() -> Self {
        Self {
            tool: "task_list".to_owned(),
            arguments: json!({"status": "ready"}),
            before: None,
            after_seconds: None,
            then: None,
        }
    }

    /// See what became of a proposed change.
    pub fn check_change(change_id: impl Serialize) -> Self {
        Self {
            tool: "change_get".to_owned(),
            arguments: json!({"change_id": change_id}),
            before: None,
            after_seconds: None,
            then: None,
        }
    }
}

/// What a model should do about `error` from `tool`, or `None` when the error
/// already says it (an invalid argument names the field and the fix).
pub fn hint(tool: &str, error: &ApiError) -> Option<&'static str> {
    let text = match (error.code.as_str(), tool) {
        ("STALE_LEASE", _) => {
            "Another holder has a newer lease on this task. Stop working on it and call \
             task_list for a ready task."
        }
        ("CONFLICT", "task_next") => {
            "Another agent took that task first. Call task_next again without an \
             idempotency_key."
        }
        ("CONFLICT", "task_claim") => {
            "The task is not ready to claim, or another agent holds it. Call task_get to see its \
             status and lease, or task_list for another ready task."
        }
        ("CONFLICT", "task_renew") => {
            "You do not hold a live lease on this task: it expired or was released. Call \
             task_get; if the status is ready, call task_claim again and use the new lease_epoch."
        }
        ("CONFLICT", "task_release") => {
            "You do not hold this task's lease any more. Call task_get to see who does."
        }
        ("CONFLICT", "change_propose") => {
            "Either you hold no live lease on this task (call task_claim first, or again if it \
             expired) or a change already exists for it. Call change_list with this task_id; \
             never retry with a new idempotency_key."
        }
        ("NOT_FOUND", _) => {
            "No such task or change in your project. Call task_list or change_list for valid ids."
        }
        ("IDEMPOTENCY_KEY_REUSED", _) => {
            "That idempotency_key was used with different arguments. Retry with the original \
             arguments, or omit the key to start a new attempt. For change_propose, call \
             change_list first."
        }
        ("UNAUTHENTICATED", _) => {
            "Your token is missing, revoked, or expired. Stop and tell the operator; retrying \
             cannot help."
        }
        ("FORBIDDEN", _) => "This token may not do that. Do not retry.",
        (_, "task_next" | "task_claim" | "task_renew" | "task_release" | "change_propose")
            if error.retryable =>
        {
            "The outcome is uncertain. Retry the same call with the same idempotency_key."
        }
        _ if error.retryable => "Retry the same call.",
        _ => return None,
    };
    Some(text)
}

#[cfg(test)]
mod tests {
    use magentos_client::ApiError;

    use super::{Next, WORKFLOW, hint};

    fn error(code: &str, retryable: bool) -> ApiError {
        ApiError {
            code: code.to_owned(),
            message: String::new(),
            retryable,
            http_status: None,
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    #[test]
    fn the_workflow_names_every_tool_a_working_loop_uses() {
        for tool in [
            "task_next",
            "task_list",
            "task_get",
            "task_claim",
            "task_renew",
            "change_propose",
            "task_release",
            "change_list",
        ] {
            assert!(WORKFLOW.contains(tool), "{tool}");
        }
        assert!(WORKFLOW.contains("renew_before"));
        assert!(WORKFLOW.contains("magentos/<task_id>-e<lease_epoch>"));
        assert!(WORKFLOW.contains("idempotency_key"));
    }

    #[test]
    fn every_error_a_model_can_act_on_has_a_hint_that_names_the_next_tool() {
        for (code, tool, names) in [
            ("STALE_LEASE", "task_renew", "task_list"),
            ("CONFLICT", "task_next", "task_next"),
            ("CONFLICT", "task_claim", "task_get"),
            ("CONFLICT", "task_renew", "task_claim"),
            ("CONFLICT", "task_release", "task_get"),
            ("CONFLICT", "change_propose", "change_list"),
            ("NOT_FOUND", "task_get", "task_list"),
            ("IDEMPOTENCY_KEY_REUSED", "change_propose", "change_list"),
        ] {
            let hint = hint(tool, &error(code, false)).unwrap_or_else(|| panic!("{code} {tool}"));
            assert!(hint.contains(names), "{code} {tool}: {hint}");
        }
    }

    #[test]
    fn an_uncertain_mutation_is_retried_under_its_own_key_and_a_read_is_just_retried() {
        let retry = error("API_UNREACHABLE", true);

        assert!(
            hint("change_propose", &retry)
                .unwrap()
                .contains("same idempotency_key")
        );
        assert_eq!(hint("task_get", &retry), Some("Retry the same call."));
    }

    #[test]
    fn a_validation_error_and_an_unknown_code_have_no_generic_hint() {
        assert_eq!(hint("task_get", &error("VALIDATION_FAILED", false)), None);
        assert_eq!(hint("task_get", &error("SOMETHING_NEW", false)), None);
    }

    #[test]
    fn next_serializes_only_what_applies() {
        let renew = serde_json::to_value(Next::renew("t-1", 2, None)).unwrap();
        assert_eq!(renew["tool"], "task_renew");
        assert_eq!(renew["arguments"]["lease_epoch"], 2);
        assert_eq!(renew["then"], "change_propose");
        assert!(renew.get("before").is_none());

        let wait = serde_json::to_value(Next::wait_then_retry()).unwrap();
        assert_eq!(wait["tool"], "task_next");
        assert!(wait["after_seconds"].as_u64().unwrap() > 0);
        assert!(renew.get("after_seconds").is_none());

        let work = serde_json::to_value(Next::find_work()).unwrap();
        assert_eq!(work["arguments"]["status"], "ready");
        assert!(work.get("then").is_none());
    }
}
