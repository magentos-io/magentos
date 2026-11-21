//! The mirrors' `pre-receive` hook, run by Git as
//! `magentos-api git-hook pre-receive` while the pushed objects are still in
//! quarantine: nothing it refuses is kept, and nothing reaches the Git host
//! before it accepted.
//!
//! The API checked the lease before starting `git receive-pack` and passes
//! what the hook needs through the environment. The hook checks the ref and
//! the commits again, then forwards the branch to the host, with the
//! connection's credential that Git also received through the environment.

use std::{
    io::{self, BufRead},
    process::{Command, Stdio},
};

use magentos_contracts::TaskId;
use magentos_domain::{PushRefusal, RefUpdate, check_scope, evaluate_push};
use uuid::Uuid;

/// The task whose lease the push was accepted for.
pub(crate) const TASK_VARIABLE: &str = "MAGENTOS_PUSH_TASK_ID";
/// The epoch of that lease.
pub(crate) const EPOCH_VARIABLE: &str = "MAGENTOS_PUSH_LEASE_EPOCH";
/// The task's base commit, which the pushed commit must descend from.
pub(crate) const BASE_VARIABLE: &str = "MAGENTOS_PUSH_BASE_SHA";
/// The repository's remote on the Git host.
pub(crate) const REMOTE_VARIABLE: &str = "MAGENTOS_PUSH_REMOTE";

/// Runs the hook named by `args` (the words after `git-hook`) and returns the
/// process exit code. Git shows what it prints as `remote:` lines.
pub fn run(args: &[String]) -> i32 {
    let result = match args {
        [hook] if hook == "pre-receive" => pre_receive(io::stdin().lock()),
        _ => Err("usage: magentos-api git-hook pre-receive".to_owned()),
    };
    match result {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("magentos: {message}");
            1
        }
    }
}

fn pre_receive(input: impl BufRead) -> Result<(), String> {
    let task_id = variable(TASK_VARIABLE)
        .and_then(|value| Uuid::parse_str(&value).map_err(|error| error.to_string()))
        .map(TaskId)?;
    let lease_epoch = variable(EPOCH_VARIABLE)
        .and_then(|value| value.parse::<i64>().map_err(|error| error.to_string()))?;
    let base_sha = variable(BASE_VARIABLE)?;
    let remote = variable(REMOTE_VARIABLE)?;

    let updates = read_updates(input)?;
    let update =
        evaluate_push(&updates, task_id, lease_epoch).map_err(|error| error.to_string())?;

    match git(&["merge-base", "--is-ancestor", &base_sha, &update.new]) {
        Ok(_) => {}
        Err(GitFailure::Exit(1)) => {
            return Err(PushRefusal::BaseNotAncestor {
                commit: update.new.clone(),
                base_sha,
            }
            .to_string());
        }
        Err(failure) => {
            return Err(format!(
                "cannot check that the push descends from the task's base commit {base_sha}: {failure}"
            ));
        }
    }

    let changed = git(&["diff", "--name-only", "-z", &base_sha, &update.new])
        .map_err(|failure| format!("cannot list the files the push changes: {failure}"))?;
    check_scope(changed.split('\0').filter(|path| !path.is_empty()))
        .map_err(|error| error.to_string())?;

    // A task branch belongs to one lease, so a later run of the same lease
    // replaces it: the update is forced.
    git_without_quarantine(&[
        "push",
        "--quiet",
        "--force",
        "--no-verify",
        &remote,
        &format!("{}:{}", update.new, update.name),
    ])
    .map_err(|failure| format!("the Git host refused the branch: {failure}"))?;
    Ok(())
}

fn variable(name: &str) -> Result<String, String> {
    std::env::var(name)
        .map_err(|_| format!("{name} is not set; the hook must be run by the Git proxy"))
}

fn read_updates(input: impl BufRead) -> Result<Vec<RefUpdate>, String> {
    input
        .lines()
        .map(|line| {
            let line = line.map_err(|error| format!("cannot read the pushed refs: {error}"))?;
            let mut fields = line.splitn(3, ' ');
            match (fields.next(), fields.next(), fields.next()) {
                (Some(old), Some(new), Some(name)) => Ok(RefUpdate {
                    old: old.to_owned(),
                    new: new.to_owned(),
                    name: name.to_owned(),
                }),
                _ => Err(format!("unexpected line from git: {line}")),
            }
        })
        .collect()
}

#[derive(Debug)]
enum GitFailure {
    Spawn(io::Error),
    Exit(i32),
    Failed(String),
}

impl std::fmt::Display for GitFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(error) => write!(formatter, "cannot run git: {error}"),
            Self::Exit(code) => write!(formatter, "git exited with {code}"),
            Self::Failed(message) => formatter.write_str(message),
        }
    }
}

/// Runs git in the hook's own repository, the mirror, whose environment Git
/// prepared: the quarantined objects are visible.
fn git(args: &[&str]) -> Result<String, GitFailure> {
    output(Command::new("git").args(args), args)
}

/// [`git`] for the push to the host: it reads the quarantined objects too, but
/// must not tell a local remote, such as a `file://` one in tests, that it is
/// itself in quarantine, or that remote refuses to update its refs.
fn git_without_quarantine(args: &[&str]) -> Result<String, GitFailure> {
    output(
        Command::new("git")
            .args(args)
            .env_remove("GIT_QUARANTINE_PATH"),
        args,
    )
}

fn output(command: &mut Command, args: &[&str]) -> Result<String, GitFailure> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(GitFailure::Spawn)?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    match output.status.code() {
        Some(code) if message.is_empty() => Err(GitFailure::Exit(code)),
        Some(1) if args.first() == Some(&"merge-base") => Err(GitFailure::Exit(1)),
        _ => Err(GitFailure::Failed(message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pushed_refs_are_read_from_git() {
        let input = "0000 1111 refs/heads/a\n2222 3333 refs/heads/b c\n";

        let updates = read_updates(input.as_bytes()).unwrap();

        assert_eq!(updates.len(), 2);
        assert_eq!(updates[1].name, "refs/heads/b c");
        assert!(read_updates("oops\n".as_bytes()).is_err());
    }

    #[test]
    fn an_unknown_hook_is_refused() {
        assert_eq!(run(&["post-receive".to_owned()]), 1);
    }
}
