//! Discussions (docs/RUNNER.md, "Discussions"): the model talks with a person
//! about the repository, read-only, and proposes a ticket only when the talk
//! settled something to change. The runner reads the ticket from its reply
//! and proposes it to Magentos; a person accepts it or not.

use std::fmt::Write as _;

use magentos_contracts::{TaskDetailResponse, TicketSpec, validate_ticket_spec};

/// The info string of the fenced block that holds a proposed ticket.
pub const TICKET_FENCE: &str = "magentos-ticket";

/// One exchange of a discussion, for a harness that starts afresh each round.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Said {
    /// What the person wrote.
    Person(String),
    /// What the model answered.
    Agent(String),
}

/// The prompt of a discussion: who the model talks with, what it may do, how
/// to propose a ticket, and the talk so far.
pub fn prompt(task: &TaskDetailResponse, transcript: &[Said]) -> String {
    let mut text = format!(
        "# Discussion\n\n\
         A person is chatting with you from Magentos. They may later want a change to the \
         repository in your working directory (commit `{sha}`, default branch \
         `{default_ref}`). This is a conversation, not a task: answer what they say, as a \
         colleague would.\n\n\
         ## Rules\n\n\
         - Answer directly by default. For a greeting (\"hello\", \"hi\"), small talk, a \
         general question, or any message that does not ask about the code, make NO tool \
         call at all: no `ls`, no README, no search. Reply in a sentence and ask what they \
         want to do. Look at the code only when the answer depends on it, and then only the \
         few files that matter.\n\
         - Read-only: you can only read files; nothing you change is kept.\n\
         - Keep replies short and conversational. A greeting gets a greeting; a question \
         gets an answer. Ask what you need to know when a request is unclear.\n\
         - Do not call Magentos and do not push: the runner does what Magentos needs.\n\n\
         ## Proposing a ticket\n\n\
         Only when the person asks for a change to the repository (a bug to fix, a feature, \
         a refactor) and you understand it well enough that another agent could do it from \
         your description alone, propose a ticket. Never propose one for a greeting, small \
         talk, or a question you can just answer. When in doubt, ask instead.\n\n\
         To propose it, end your reply with one fenced block whose info string is \
         `{TICKET_FENCE}` holding a JSON object:\n\n\
         ```{TICKET_FENCE}\n\
         {{\"title\": \"Short imperative title\", \"goal\": \"What to change and why, \
         self-sufficient\", \"acceptance_criteria\": [\"...\"], \"paths\": [\"src/...\"], \
         \"out_of_scope\": [\"...\"], \"open_questions\": [\"...\"]}}\n\
         ```\n\n\
         `title` and `goal` are required, the lists optional. Paths are relative to the \
         repository root. The person reads the ticket, may edit it, and creates it: say in \
         a sentence that you proposed one. Propose again with a new block when the talk \
         changes it.\n\n\
         ## Conversation\n",
        sha = task.task.base_sha,
        default_ref = task.repository.default_ref,
    );
    let opening = task.task.description.trim();
    let _ = write!(
        text,
        "\nThe person: {}\n",
        if opening.is_empty() {
            task.task.title.trim()
        } else {
            opening
        }
    );
    for said in transcript {
        match said {
            Said::Person(body) => {
                let _ = write!(text, "\nThe person: {}\n", body.trim());
            }
            Said::Agent(body) => {
                let _ = write!(text, "\nYou: {}\n", body.trim());
            }
        }
    }
    text.push_str("\nReply to the person's last message.\n");
    text
}

/// The ticket the last `magentos-ticket` block of `reply` proposes: `None`
/// when there is no block, an error that says why when the block is not a
/// valid ticket.
pub fn ticket_in(reply: &str) -> Option<Result<TicketSpec, String>> {
    let opening = format!("```{TICKET_FENCE}");
    let start = reply.rfind(&opening)?;
    let body = &reply[start + opening.len()..];
    let body = body.split_once('\n').map_or("", |(_, rest)| rest);
    let Some(end) = body.find("```") else {
        return Some(Err("the ticket block is never closed".to_owned()));
    };
    Some(
        serde_json::from_str::<TicketSpec>(body[..end].trim())
            .map_err(|error| format!("the ticket is not valid JSON: {error}"))
            .and_then(|spec| {
                validate_ticket_spec(&spec)
                    .map_err(|error| format!("the ticket is not valid: {error}"))?;
                Ok(spec)
            }),
    )
}

/// The last ticket block of the text a harness printed, which may carry
/// JSON lines of its own: the block of the last line whose `result` or text
/// holds one, else of the plain text.
pub fn ticket_in_output(output: &str) -> Option<Result<TicketSpec, String>> {
    for line in output.lines().rev() {
        if !line.contains(TICKET_FENCE) {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line)
            && let Some(text) = value["result"].as_str()
            && let Some(found) = ticket_in(text)
        {
            return Some(found);
        }
    }
    ticket_in(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICKET: &str = "Sure, here it is.\n\n```magentos-ticket\n{\"title\": \"Retry the clone\", \
        \"goal\": \"The runner gives up on the first network error.\", \
        \"acceptance_criteria\": [\"A transient error is retried twice\"]}\n```\n";

    #[test]
    fn a_reply_without_a_block_proposes_nothing() {
        assert_eq!(ticket_in("Hello! How can I help?"), None);
        assert_eq!(ticket_in("```rust\nfn main() {}\n```"), None);
    }

    #[test]
    fn a_block_reads_as_a_ticket() {
        let spec = ticket_in(TICKET).unwrap().unwrap();
        assert_eq!(spec.title, "Retry the clone");
        assert_eq!(spec.acceptance_criteria.len(), 1);
    }

    #[test]
    fn the_last_block_wins_and_a_broken_one_says_why() {
        let two = format!(
            "{TICKET}\nActually:\n```magentos-ticket\n{{\"title\": \"Retry twice\", \"goal\": \"g\"}}\n```"
        );
        assert_eq!(ticket_in(&two).unwrap().unwrap().title, "Retry twice");
        assert!(
            ticket_in("```magentos-ticket\n{\"title\": \"x\"}\n```")
                .unwrap()
                .is_err()
        );
        assert!(
            ticket_in("```magentos-ticket\n{\"title\": \"x\"")
                .unwrap()
                .is_err()
        );
        assert!(
            ticket_in("```magentos-ticket\n{\"title\": \" \", \"goal\": \"g\"}\n```")
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn a_block_is_found_in_stream_json_output() {
        let line = serde_json::json!({"type": "result", "result": TICKET}).to_string();
        let output = format!("{{\"type\":\"system\"}}\n{line}\n");
        assert_eq!(
            ticket_in_output(&output).unwrap().unwrap().title,
            "Retry the clone"
        );
        assert_eq!(
            ticket_in_output(TICKET).unwrap().unwrap().title,
            "Retry the clone"
        );
    }

    #[test]
    fn the_prompt_holds_the_opening_and_the_talk_so_far() {
        let detail: TaskDetailResponse = serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "mrn": "mrn:io.magentos:task:00000000-0000-0000-0000-000000000001",
            "repository_id": "00000000-0000-0000-0000-000000000002",
            "title": "hello",
            "description": "hello",
            "priority": 0,
            "base_sha": "a".repeat(40),
            "status": "claimed",
            "version": 1,
            "created_at": "2026-12-10T00:00:00Z",
            "attempts": 1,
            "max_attempts": 3,
            "kind": "discussion",
            "project_id": "00000000-0000-0000-0000-000000000003",
            "owner": null,
            "repository": {
                "id": "00000000-0000-0000-0000-000000000002",
                "git_remote_url": "https://example.com/r.git",
                "default_ref": "main",
                "connection_id": null
            },
            "lease": null,
            "external_link": null,
            "history": []
        }))
        .unwrap();
        let text = prompt(
            &detail,
            &[
                Said::Agent("Hi! What can I do?".into()),
                Said::Person("The clone fails".into()),
            ],
        );
        assert!(text.contains("The person: hello\n"));
        assert!(text.contains("You: Hi! What can I do?"));
        assert!(
            text.ends_with("The person: The clone fails\n\nReply to the person's last message.\n")
        );
        assert!(text.contains("Never propose one for a greeting"));
    }
}
