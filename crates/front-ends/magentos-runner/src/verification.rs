//! Tests and reviews of a change (docs/VERIFICATION.md): which checks a test
//! runs when the repository names none, what a reviewer is asked, and how its
//! answer is read.
//!
//! A test runs every check to the end, whether or not an earlier one failed,
//! and reports each as it finishes. A review is a harness run read-only on the
//! change's commit, which answers in one fenced block.

use std::path::Path;

use magentos_contracts::{VerificationCheck, VerificationCheckStatus};
use serde::Deserialize;

use crate::{
    checks::CheckOutcome,
    config::{Check, CommandLine, Span},
};

/// The info string of the fenced block that holds a review's verdict.
pub const REVIEW_FENCE: &str = "magentos-review";

/// A test's checks when the repository's `.magentos.toml` names none: what a
/// project of that stack always runs, found by its manifests in `dir`. A
/// repository with several stacks gets each one's checks, named after it
/// (`rust:test`, `python:test`).
pub fn preset_checks(dir: &Path) -> Vec<Check> {
    let has = |name: &str| dir.join(name).exists();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let mut stacks: Vec<(&str, Vec<Check>)> = Vec::new();

    if has("Cargo.toml") {
        stacks.push((
            "rust",
            vec![
                shell("fmt", "cargo fmt --all --check"),
                shell(
                    "clippy",
                    "cargo clippy --workspace --all-targets -- -D warnings",
                ),
                shell("test", "cargo test --workspace"),
            ],
        ));
    }
    if has("go.mod") {
        stacks.push((
            "go",
            vec![
                shell("fmt", "test -z \"$(gofmt -l .)\""),
                shell("vet", "go vet ./..."),
                shell("test", "go test ./..."),
            ],
        ));
    }
    if has("pyproject.toml") || has("requirements.txt") || has("setup.py") {
        let config = read("pyproject.toml");
        let mut checks = Vec::new();
        if config.contains("[tool.ruff") || has("ruff.toml") || has(".ruff.toml") {
            checks.push(shell("lint", "python -m ruff check ."));
        }
        if config.contains("[tool.mypy") || has("mypy.ini") {
            checks.push(shell("types", "python -m mypy ."));
        }
        checks.push(shell("test", "python -m pytest"));
        stacks.push(("python", checks));
    }
    if has("pom.xml") {
        let build = if has("mvnw") { "./mvnw" } else { "mvn" };
        stacks.push((
            "java",
            vec![shell("verify", &format!("{build} -B -ntp verify"))],
        ));
    } else if has("build.gradle") || has("build.gradle.kts") {
        let build = if has("gradlew") {
            "./gradlew"
        } else {
            "gradle"
        };
        stacks.push((
            "java",
            vec![shell("check", &format!("{build} check --no-daemon"))],
        ));
    }
    if has("package.json") {
        stacks.push(("node", vec![shell("test", "npm ci && npm test")]));
    }

    let several = stacks.len() > 1;
    stacks
        .into_iter()
        .flat_map(|(stack, checks)| {
            checks.into_iter().map(move |mut check| {
                if several {
                    check.name = format!("{stack}:{}", check.name);
                }
                check
            })
        })
        .collect()
}

fn shell(name: &str, line: &str) -> Check {
    Check {
        name: name.to_owned(),
        run: CommandLine::Shell(line.to_owned()),
        timeout: Span::seconds(30 * 60),
        env: Default::default(),
        sidecar: None,
    }
}

/// What a test reports for `outcomes`, with `pending` the checks not run yet
/// (shown as running) so the report lists every check from the start.
pub fn report(outcomes: &[CheckOutcome], pending: &[&str]) -> Vec<VerificationCheck> {
    outcomes
        .iter()
        .map(|outcome| VerificationCheck {
            name: outcome.name.clone(),
            status: if outcome.passed {
                VerificationCheckStatus::Passed
            } else {
                VerificationCheckStatus::Failed
            },
            tail: if outcome.passed {
                String::new()
            } else {
                outcome.tail.clone()
            },
            duration_ms: u64::try_from(outcome.duration.as_millis()).unwrap_or(u64::MAX),
        })
        .chain(pending.iter().map(|name| VerificationCheck {
            name: (*name).to_owned(),
            status: VerificationCheckStatus::Running,
            tail: String::new(),
            duration_ms: 0,
        }))
        .collect()
}

/// The prompt of a review: what to read, what to look for, how to answer.
pub fn review_prompt(title: &str, description: &str, base_sha: &str, commit_sha: &str) -> String {
    format!(
        "# Review\n\n\
         You review a change another agent made, as a careful colleague would. The repository \
         is in your working directory at the change's commit `{commit_sha}`; the change is \
         everything since `{base_sha}`: read it with `git diff {base_sha}..{commit_sha}` and \
         `git log {base_sha}..{commit_sha}`.\n\n\
         The task was: **{title}**\n\n{description}\n\n\
         ## Rules\n\n\
         - Read only: nothing you change is kept, and you do not push.\n\
         - Approve when the change does what the task asked, is correct, and leaves the \
         repository no worse. Reject for a bug, a missing piece of the task, a test that does \
         not test, or a risk the author did not see. Style nits alone are no reason to reject.\n\
         - Do not call Magentos: the runner reports your verdict.\n\n\
         ## Answer\n\n\
         End your reply with one fenced block whose info string is `{REVIEW_FENCE}` holding a \
         JSON object. `approved` is true or false; `findings` lists, one issue each, what is \
         wrong (empty when you approve, and required when you reject):\n\n\
         ```{REVIEW_FENCE}\n\
         {{\"approved\": false, \"findings\": [\"src/lib.rs:42 divides by zero when n is 0\"]}}\n\
         ```\n"
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    approved: bool,
    #[serde(default)]
    findings: Vec<String>,
}

/// The verdict of the last `magentos-review` block in `reply`: `None` when
/// there is no block, an error that says why when it is not a valid verdict.
pub fn verdict_in(reply: &str) -> Option<Result<(bool, Vec<String>), String>> {
    let opening = format!("```{REVIEW_FENCE}");
    let start = reply.rfind(&opening)?;
    let body = &reply[start + opening.len()..];
    let body = body.split_once('\n').map_or("", |(_, rest)| rest);
    let Some(end) = body.find("```") else {
        return Some(Err("the verdict block is never closed".to_owned()));
    };
    Some(
        serde_json::from_str::<Verdict>(body[..end].trim())
            .map_err(|error| format!("the verdict is not valid JSON: {error}"))
            .and_then(|verdict| {
                if !verdict.approved && verdict.findings.is_empty() {
                    return Err("a rejection says what is wrong".to_owned());
                }
                Ok((verdict.approved, verdict.findings))
            }),
    )
}

/// The last verdict in what a harness printed, which may be JSON lines with
/// the reply in a `result` field.
pub fn verdict_in_output(output: &str) -> Option<Result<(bool, Vec<String>), String>> {
    for line in output.lines().rev() {
        if !line.contains(REVIEW_FENCE) {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line)
            && let Some(text) = value["result"].as_str()
            && let Some(found) = verdict_in(text)
        {
            return Some(found);
        }
    }
    verdict_in(output)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A directory holding the named files, for one test.
    fn project(files: &[(&str, &str)]) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "magentos-preset-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, content) in files {
            std::fs::write(dir.join(name), content).unwrap();
        }
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let names = preset_checks(dir).into_iter().map(|c| c.name).collect();
        std::fs::remove_dir_all(dir).unwrap();
        names
    }

    #[test]
    fn each_stack_gets_the_checks_its_toolchain_has() {
        assert_eq!(
            names(&project(&[("Cargo.toml", "")])),
            ["fmt", "clippy", "test"]
        );
        assert_eq!(names(&project(&[("go.mod", "")])), ["fmt", "vet", "test"]);
        assert_eq!(names(&project(&[("pom.xml", "")])), ["verify"]);
        assert_eq!(names(&project(&[("build.gradle.kts", "")])), ["check"]);
        assert_eq!(names(&project(&[("requirements.txt", "")])), ["test"]);
        assert!(names(&project(&[])).is_empty());
    }

    #[test]
    fn python_lints_and_types_only_where_the_project_configured_them() {
        let dir = project(&[(
            "pyproject.toml",
            "[tool.ruff]
[tool.mypy]
",
        )]);
        assert_eq!(names(&dir), ["lint", "types", "test"]);
    }

    #[test]
    fn a_wrapper_is_used_when_the_repository_ships_one() {
        let dir = project(&[("pom.xml", ""), ("mvnw", "")]);
        let checks = preset_checks(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(checks[0].run.to_string(), "./mvnw -B -ntp verify");
    }

    #[test]
    fn a_repository_with_several_stacks_names_each_check_after_its_stack() {
        let dir = project(&[("Cargo.toml", ""), ("package.json", "")]);
        assert_eq!(
            names(&dir),
            ["rust:fmt", "rust:clippy", "rust:test", "node:test"]
        );
    }

    #[test]
    fn a_report_lists_finished_checks_and_those_still_to_run() {
        let outcomes = [
            CheckOutcome {
                name: "fmt".to_owned(),
                passed: true,
                duration: Duration::from_secs(2),
                tail: "ignored".to_owned(),
            },
            CheckOutcome {
                name: "clippy".to_owned(),
                passed: false,
                duration: Duration::from_millis(1500),
                tail: "unused variable".to_owned(),
            },
        ];
        let checks = report(&outcomes, &["test"]);
        assert_eq!(checks.len(), 3);
        assert_eq!(checks[0].status, VerificationCheckStatus::Passed);
        assert_eq!(checks[0].tail, "");
        assert_eq!(checks[1].status, VerificationCheckStatus::Failed);
        assert_eq!(checks[1].tail, "unused variable");
        assert_eq!(checks[1].duration_ms, 1500);
        assert_eq!(checks[2].status, VerificationCheckStatus::Running);
    }

    #[test]
    fn the_last_verdict_block_is_read() {
        let reply = "Looks fine.\n```magentos-review\n{\"approved\": true}\n```\n";
        assert_eq!(verdict_in(reply), Some(Ok((true, Vec::new()))));
        let reply = "```magentos-review\n{\"approved\": false, \"findings\": [\"bug\"]}\n```";
        assert_eq!(verdict_in(reply), Some(Ok((false, vec!["bug".to_owned()]))));
        assert_eq!(verdict_in("no block"), None);
    }

    #[test]
    fn a_rejection_without_findings_or_an_unclosed_block_is_no_verdict() {
        assert!(
            verdict_in("```magentos-review\n{\"approved\": false}\n```")
                .unwrap()
                .is_err()
        );
        assert!(
            verdict_in("```magentos-review\n{\"approved\": true}")
                .unwrap()
                .is_err()
        );
        assert!(
            verdict_in("```magentos-review\n{\"approved\": 1}\n```")
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn a_verdict_is_found_in_a_harness_json_line() {
        let line = serde_json::json!({
            "result": "ok\n```magentos-review\n{\"approved\": true}\n```"
        });
        assert_eq!(
            verdict_in_output(&format!("{{}}\n{line}\n")),
            Some(Ok((true, Vec::new())))
        );
    }

    #[test]
    fn the_prompt_names_the_diff_and_the_answer_format() {
        let prompt = review_prompt("Fix it", "details", "aaa", "bbb");
        assert!(prompt.contains("git diff aaa..bbb"));
        assert!(prompt.contains("```magentos-review"));
    }
}
