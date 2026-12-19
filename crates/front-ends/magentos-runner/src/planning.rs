//! Planning sessions (docs/DUTIES.md): a `plan`, `design`, or `orchestrate`
//! task is worked read-only like a discussion, and the model answers with a
//! fenced block the runner reads: a split into subtasks, which the runner
//! sends to Magentos with the lease of the plan task. The model never calls
//! Magentos; the server checks the duty, the limits, and the lease.

use std::fmt::Write as _;

use magentos_contracts::{SubtaskSpec, TaskDetailResponse, TaskKind, validate_split};

/// The info string of the fenced block that holds a split.
pub const SPLIT_FENCE: &str = "magentos-split";

/// The prompt of a planning task: what to read, what to answer with, and the
/// rules that keep the model from changing anything.
pub fn prompt(task: &TaskDetailResponse) -> String {
    let kind = task.task.kind;
    let mut text = format!(
        "# {title}\n\nYou are working a `{kind}` task for Magentos, read-only: you can only \
         read files in your working directory (commit `{sha}`); nothing you change is kept. \
         Do not call Magentos and do not push: the runner does what Magentos needs.\n\n\
         ## The task\n\n{description}\n",
        title = task.task.title,
        kind = kind.as_str(),
        sha = task.task.base_sha,
        description = if task.task.description.trim().is_empty() {
            "(no description)"
        } else {
            task.task.description.trim()
        },
    );
    match kind {
        TaskKind::Plan => {
            let _ = write!(
                text,
                "\n## What to do\n\nSplit the work above into subtasks that one agent can each \
                 finish in one change, in an order that works. Read only what you need to size \
                 them. Give each a short imperative `title` and a `description` another agent \
                 could work from alone. Use `depends_on` (positions of earlier subtasks) only \
                 where one really must wait for another. Prefer fewer, larger-grained subtasks \
                 to many tiny ones.\n\n\
                 End your reply with one fenced block whose info string is `{SPLIT_FENCE}` \
                 holding a JSON list:\n\n\
                 ```{SPLIT_FENCE}\n\
                 [{{\"title\": \"Add the table\", \"description\": \"...\", \"priority\": 0}}, \
                 {{\"title\": \"Expose it\", \"description\": \"...\", \"depends_on\": [0]}}]\n\
                 ```\n\n\
                 Say in a sentence why you split it this way.\n"
            );
        }
        TaskKind::Design => {
            text.push_str(
                "\n## What to do\n\nPropose design options for the open decisions in the goal \
                 above, each with a summary, its trade-offs, and your recommendation. When \
                 several options are viable, list them all and say which you recommend: a \
                 person decides, and you never choose silently among several.\n",
            );
        }
        _ => {
            text.push_str(
                "\n## What to do\n\nSummarise where the work stands and what should happen \
                 next.\n",
            );
        }
    }
    text
}

/// The split a reply proposes, or the reason it cannot be used. `None` when
/// the reply holds no split block.
pub fn split_in(reply: &str) -> Option<Result<Vec<SubtaskSpec>, String>> {
    let opening = format!("```{SPLIT_FENCE}");
    let start = reply.rfind(&opening)?;
    let body = &reply[start + opening.len()..];
    let end = body.find("```").unwrap_or(body.len());
    let json = body[..end].trim();
    let specs: Vec<SubtaskSpec> = match serde_json::from_str(json) {
        Ok(specs) => specs,
        Err(error) => {
            return Some(Err(format!(
                "the split is not a JSON list of subtasks: {error}"
            )));
        }
    };
    let request = magentos_contracts::SplitTaskRequest {
        subtasks: specs.clone(),
        reason: None,
        dry_run: false,
        planning_task_id: None,
        lease_epoch: None,
    };
    Some(
        validate_split(&request)
            .map(|()| specs)
            .map_err(|error| error.to_string()),
    )
}

/// The same, looking through a harness's whole output for the last block.
pub fn split_in_output(output: &str) -> Option<Result<Vec<SubtaskSpec>, String>> {
    split_in(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_with_a_split_block_yields_the_subtasks() {
        let reply = "I split it in two.\n\n```magentos-split\n[{\"title\":\"A\"},{\"title\":\"B\",\"depends_on\":[0]}]\n```\n";
        let specs = split_in(reply).unwrap().unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[1].depends_on, [0]);
    }

    #[test]
    fn the_last_block_wins() {
        let reply = "```magentos-split\n[{\"title\":\"old\"}]\n```\nLater:\n```magentos-split\n[{\"title\":\"new\"}]\n```";
        assert_eq!(split_in(reply).unwrap().unwrap()[0].title, "new");
    }

    #[test]
    fn a_reply_without_a_block_proposes_nothing_and_a_bad_one_says_why() {
        assert!(split_in("just talking").is_none());
        assert!(
            split_in("```magentos-split\nnot json\n```")
                .unwrap()
                .is_err()
        );
        assert!(split_in("```magentos-split\n[]\n```").unwrap().is_err());
        assert!(
            split_in("```magentos-split\n[{\"title\":\"a\",\"depends_on\":[3]}]\n```")
                .unwrap()
                .is_err()
        );
    }
}
