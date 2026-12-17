//! Running the local checks of `.magentos.toml` in a worktree.
//!
//! They gate a proposal: the runner proposes only work whose checks passed.
//! Their output is not evidence for the server, which trusts only what its own
//! verifiers reproduce.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use magentos_contracts::OutputSource;

use crate::{
    config::{Check, CommandLine},
    executor::Container,
    live::Live,
    process::{Process, Spec},
    secrets::TaskEnvironment,
};

/// How long a check that timed out gets to stop.
const GRACE: Duration = Duration::from_secs(5);

/// The result of one check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOutcome {
    /// Its name.
    pub name: String,
    /// Whether it exited with success in time.
    pub passed: bool,
    /// How long it ran.
    pub duration: Duration,
    /// The last lines of its output, or why it did not run.
    pub tail: String,
}

/// Runs `checks` in `dir` in order, appending their output to `log`, and stops
/// at the first that fails. Each check gets every secret of the task, which
/// replaces a variable of its `env` with the same name, and the values are
/// redacted from its output.
pub async fn run_checks(
    checks: &[Check],
    dir: &Path,
    log: &Path,
    secrets: &TaskEnvironment,
    container: Option<&Container>,
    live: Option<&Live>,
) -> Vec<CheckOutcome> {
    let mut outcomes = Vec::new();
    for check in checks {
        let outcome = run_check(check, dir, log, secrets, container, live).await;
        let passed = outcome.passed;
        outcomes.push(outcome);
        if !passed {
            break;
        }
    }
    outcomes
}

async fn run_check(
    check: &Check,
    dir: &Path,
    log: &Path,
    secrets: &TaskEnvironment,
    container: Option<&Container>,
    live: Option<&Live>,
) -> CheckOutcome {
    let started = Instant::now();
    if let CommandLine::Refused(reason) = &check.run {
        return CheckOutcome {
            name: check.name.clone(),
            passed: false,
            duration: started.elapsed(),
            tail: reason.clone(),
        };
    }
    let (program, args) = match &check.run {
        CommandLine::Shell(line) if cfg!(windows) => {
            ("cmd".to_owned(), vec!["/C".to_owned(), line.clone()])
        }
        CommandLine::Shell(line) => ("sh".to_owned(), vec!["-c".to_owned(), line.clone()]),
        CommandLine::Argv(argv) => (argv[0].clone(), argv[1..].to_vec()),
        CommandLine::Refused(_) => unreachable!("a refused check returned above"),
    };
    let spec = Spec {
        program,
        args,
        cwd: dir.to_owned(),
        env: check
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .chain(secrets.checks_env())
            .collect(),
        env_remove: crate::harness::SCRUBBED_VARIABLES
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
        stdin: None,
        keep_stdin: false,
        redactor: secrets.redactor(),
        log: log.to_owned(),
        live: live.map(|live| (live.clone(), OutputSource::Check)),
    };
    let spec = match container {
        Some(container) => container.for_check(check).wrap(spec),
        None => spec,
    };
    let outcome = |passed, tail| CheckOutcome {
        name: check.name.clone(),
        passed,
        duration: started.elapsed(),
        tail,
    };
    let mut process = match Process::spawn(&spec).await {
        Ok(process) => process,
        Err(error) => return outcome(false, error.to_string()),
    };
    match tokio::time::timeout(check.timeout.0, process.wait()).await {
        Ok(Ok(status)) => outcome(status.success(), process.tail()),
        Ok(Err(error)) => outcome(false, error.to_string()),
        Err(_) => {
            process.terminate(GRACE).await;
            let tail = format!(
                "{}\n(stopped after {} s)",
                process.tail(),
                check.timeout.0.as_secs()
            );
            outcome(false, tail)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::config::Span;

    fn check(name: &str, line: &str, timeout: u64) -> Check {
        Check {
            name: name.to_owned(),
            run: CommandLine::Shell(line.to_owned()),
            timeout: Span::seconds(timeout),
            env: BTreeMap::new(),
            sidecar: None,
        }
    }

    #[tokio::test]
    async fn checks_run_in_order_and_stop_at_the_first_failure() {
        let dir = std::env::temp_dir().join(format!("magentos-checks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("checks.log");

        let outcomes = run_checks(
            &[
                check("fmt", "echo formatted", 10),
                check("test", "echo 'error: 1 failed'; exit 1", 10),
                check("never", "echo never", 10),
            ],
            &dir,
            &log,
            &TaskEnvironment::default(),
            None,
            None,
        )
        .await;

        assert_eq!(outcomes.len(), 2);
        assert!(outcomes[0].passed);
        assert!(!outcomes[1].passed);
        assert_eq!(outcomes[1].tail, "error: 1 failed");
        assert!(std::fs::read_to_string(&log).unwrap().contains("formatted"));
    }

    #[tokio::test]
    async fn a_check_that_runs_too_long_fails() {
        let dir = std::env::temp_dir();

        let outcomes = run_checks(
            &[check("slow", "sleep 30", 1)],
            &dir,
            &dir.join(format!("magentos-slow-{}.log", uuid::Uuid::new_v4())),
            &TaskEnvironment::default(),
            None,
            None,
        )
        .await;

        assert!(!outcomes[0].passed);
        assert!(outcomes[0].tail.contains("stopped after 1 s"));
        assert!(outcomes[0].duration < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn a_check_gets_every_secret_and_its_output_hides_them() {
        use magentos_contracts::{ProjectId, SecretExposure, SecretName, SecretScope, TaskSecret};

        let dir = std::env::temp_dir().join(format!("magentos-checks-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("checks.log");
        let secret = |name: &str, value: &str, exposure| TaskSecret {
            name: SecretName::new(name).unwrap(),
            value: value.to_owned(),
            exposure,
            scope: SecretScope::Project(ProjectId(uuid::Uuid::nil())),
        };
        let secrets = TaskEnvironment::new(vec![
            secret("DB_URL", "postgres://hidden", SecretExposure::Checks),
            secret("API_KEY", "sk-hidden", SecretExposure::Harness),
        ]);

        let outcomes = run_checks(
            &[check(
                "print",
                "echo \"db=$DB_URL key=$API_KEY\"; exit 1",
                10,
            )],
            &dir,
            &log,
            &secrets,
            None,
            None,
        )
        .await;

        assert_eq!(outcomes[0].tail, "db=[secret DB_URL] key=[secret API_KEY]");
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(logged.contains("db=[secret DB_URL]"), "{logged}");
        assert!(!logged.contains("hidden"), "{logged}");
    }
}
