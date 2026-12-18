//! Turning a harness configuration into the process to start.

use std::path::{Path, PathBuf};

use crate::{
    config::{Check, HarnessConfig, InputMode, PromptVia},
    messages::user_line,
    process::Spec,
    secrets::TaskEnvironment,
};

/// Variables the harness must never see: with a token, the model could claim,
/// release, or propose by itself, and an orphaned harness could still act.
pub const SCRUBBED_VARIABLES: [&str; 2] = ["MAGENTOS_TOKEN", "MAGENTOS_OPERATOR_TOKEN"];

/// Git commands the model needs to commit its work, which a harness that asks
/// permission per command is allowed to run.
pub const GIT_COMMANDS: [&str; 7] = [
    "git add",
    "git commit",
    "git status",
    "git diff",
    "git log",
    "git ls-files",
    "git show",
];

/// What the placeholders of a harness command stand for.
#[derive(Clone, Debug)]
pub struct Launch<'a> {
    /// The rendered prompt.
    pub prompt: &'a str,
    /// The file holding it.
    pub prompt_file: &'a Path,
    /// The agent's model, if it declares one.
    pub model: Option<&'a str>,
    /// The task's worktree, where the harness runs.
    pub worktree: &'a Path,
    /// The task.
    pub task_id: &'a str,
    /// The worktree's branch.
    pub branch: &'a str,
    /// The checks the model must be allowed to run.
    pub checks: &'a [Check],
    /// Whether the model may only read (a discussion): the harness's
    /// `read_only_args` replace its `allow_args`.
    pub read_only: bool,
    /// Whether the harness runs in a container made for the task: the
    /// container is the sandbox, so the harness may run any command in it
    /// instead of asking permission for each.
    pub sandboxed: bool,
    /// The task's secrets: the harness gets those it may see, and none of
    /// their values reaches its log.
    pub secrets: &'a TaskEnvironment,
    /// Where the harness's output goes.
    pub log: PathBuf,
}

/// The process that starts `harness` for `launch`.
pub fn spec(harness: &HarnessConfig, launch: &Launch<'_>) -> Spec {
    let fill = |arg: &str| {
        arg.replace("{prompt_file}", &launch.prompt_file.to_string_lossy())
            .replace("{prompt}", launch.prompt)
            .replace("{model}", launch.model.unwrap_or_default())
            .replace("{worktree}", &launch.worktree.to_string_lossy())
            .replace("{task_id}", launch.task_id)
            .replace("{branch}", launch.branch)
    };
    let mut argv: Vec<String> = harness.command.iter().map(|arg| fill(arg)).collect();
    if launch.model.is_some() {
        argv.extend(harness.model_args.iter().map(|arg| fill(arg)));
    }
    if launch.read_only {
        argv.extend(harness.read_only_args.iter().map(|arg| fill(arg)));
    } else if !harness.allow_args.is_empty() {
        let allowed = GIT_COMMANDS
            .iter()
            .map(|command| (*command).to_owned())
            .chain(launch.checks.iter().map(|check| check.run.to_string()));
        for command in allowed {
            argv.extend(
                harness
                    .allow_args
                    .iter()
                    .map(|arg| arg.replace("{command}", &command)),
            );
        }
    }
    if launch.sandboxed
        && !launch.read_only
        && let Some(at) = argv.iter().position(|arg| arg == "--permission-mode")
        && let Some(mode) = argv.get_mut(at + 1)
    {
        // Claude Code would otherwise stop at every command it was not given.
        "bypassPermissions".clone_into(mode);
    }
    let program = argv.remove(0);
    let mut env: Vec<(String, String)> = harness
        .env
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    env.extend(launch.secrets.harness_env());
    env.extend([
        ("MAGENTOS_TASK_ID".to_owned(), launch.task_id.to_owned()),
        ("MAGENTOS_BRANCH".to_owned(), launch.branch.to_owned()),
        (
            "MAGENTOS_PROMPT_FILE".to_owned(),
            launch.prompt_file.to_string_lossy().into_owned(),
        ),
    ]);
    Spec {
        program,
        args: argv,
        cwd: launch.worktree.to_owned(),
        env,
        env_remove: SCRUBBED_VARIABLES
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
        stdin: match harness.input {
            InputMode::StreamJson => Some(user_line(launch.prompt)),
            InputMode::NextRound => {
                (harness.prompt_via == PromptVia::Stdin).then(|| launch.prompt.to_owned())
            }
        },
        keep_stdin: harness.input == InputMode::StreamJson,
        redactor: launch.secrets.redactor(),
        log: launch.log.clone(),
        live: None,
    }
}

/// Whether `program` can be found: a path that exists, or a name on `PATH`.
pub fn is_installed(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(program);
        candidate.is_file() || (cfg!(windows) && candidate.with_extension("exe").is_file())
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        config::{CommandLine, Span},
        presets::preset,
    };

    static NO_SECRETS: TaskEnvironment = TaskEnvironment::NONE;

    fn launch<'a>(model: Option<&'a str>, checks: &'a [Check]) -> Launch<'a> {
        Launch {
            prompt: "Do it",
            prompt_file: Path::new("/runs/prompt.md"),
            model,
            worktree: Path::new("/wt"),
            task_id: "t1",
            branch: "magentos/t1-e1",
            checks,
            read_only: false,
            sandboxed: false,
            secrets: &NO_SECRETS,
            log: PathBuf::from("/runs/harness.log"),
        }
    }

    #[test]
    fn the_claude_preset_gets_the_prompt_model_and_permissions() {
        let checks = [Check {
            name: "test".to_owned(),
            run: CommandLine::Argv(vec!["cargo".into(), "test".into()]),
            timeout: Span::seconds(60),
            env: BTreeMap::new(),
            sidecar: None,
        }];

        let spec = spec(
            &preset("claude-code").unwrap(),
            &launch(Some("opus"), &checks),
        );

        assert_eq!(spec.program, "claude");
        assert_eq!(spec.args[..3], ["-p", "--input-format", "stream-json"]);
        let joined = spec.args.join(" ");
        assert!(joined.contains("--model opus"));
        assert!(joined.contains("--allowedTools Bash(git commit:*)"));
        assert!(joined.contains("--allowedTools Bash(git ls-files:*)"));
        assert!(joined.contains("--allowedTools Bash(git show:*)"));
        assert!(joined.contains("--disallowedTools PowerShell"));
        assert!(joined.contains("--allowedTools Bash(cargo test:*)"));
        assert!(!joined.contains("push"));
        assert_eq!(spec.cwd, Path::new("/wt"));
        assert!(spec.env_remove.contains(&"MAGENTOS_TOKEN".to_owned()));
        assert!(spec.env.contains(&("MAGENTOS_TASK_ID".into(), "t1".into())));
        assert_eq!(spec.stdin, Some(user_line("Do it")));
        assert!(spec.keep_stdin);
    }

    #[test]
    fn a_read_only_run_gets_only_reading_tools_and_no_command() {
        let checks = [Check {
            name: "test".to_owned(),
            run: CommandLine::Argv(vec!["cargo".into(), "test".into()]),
            timeout: Span::seconds(60),
            env: BTreeMap::new(),
            sidecar: None,
        }];

        let spec = spec(
            &preset("claude-code").unwrap(),
            &Launch {
                read_only: true,
                sandboxed: false,
                ..launch(Some("opus"), &checks)
            },
        );

        let joined = spec.args.join(" ");
        assert!(joined.contains("--tools Read,Grep,Glob"));
        assert!(!joined.contains("--allowedTools"));
        assert!(!joined.contains("Bash"));
        assert!(joined.contains("--model opus"));
    }

    #[test]
    fn without_a_model_the_model_args_are_left_out() {
        let spec = spec(&preset("opencode").unwrap(), &launch(None, &[]));

        assert_eq!(spec.args, ["run", "Do it"]);
    }

    #[test]
    fn stdin_and_file_prompts_fill_their_placeholders() {
        let harness = HarnessConfig {
            command: vec!["agent".into(), "--prompt-file={prompt_file}".into()],
            model_args: Vec::new(),
            allow_args: Vec::new(),
            read_only_args: Vec::new(),
            prompt_via: PromptVia::Stdin,
            env: BTreeMap::from([("A".to_owned(), "1".to_owned())]),
            skills_dir: None,
            input: InputMode::NextRound,
        };

        let spec = spec(&harness, &launch(None, &[]));

        assert_eq!(spec.args, ["--prompt-file=/runs/prompt.md"]);
        assert_eq!(spec.stdin.as_deref(), Some("Do it"));
        assert!(spec.env.contains(&("A".into(), "1".into())));
    }

    #[test]
    fn programs_are_found_on_the_path() {
        assert!(is_installed("git"));
        assert!(!is_installed("magentos-no-such-program"));
        assert!(!is_installed("/no/such/program"));
    }

    #[test]
    fn the_harness_gets_only_the_secrets_it_may_see() {
        use magentos_contracts::{ProjectId, SecretExposure, SecretName, SecretScope, TaskSecret};

        let secret = |name: &str, exposure| TaskSecret {
            name: SecretName::new(name).unwrap(),
            value: format!("{name}-value"),
            exposure,
            scope: SecretScope::Project(ProjectId(uuid::Uuid::nil())),
        };
        let secrets = TaskEnvironment::new(vec![
            secret("ONLY_CHECKS", SecretExposure::Checks),
            secret("SEEN", SecretExposure::Harness),
        ]);
        let spec = spec(
            &preset("opencode").unwrap(),
            &Launch {
                secrets: &secrets,
                ..launch(None, &[])
            },
        );

        assert!(spec.env.contains(&("SEEN".into(), "SEEN-value".into())));
        assert!(!spec.env.iter().any(|(name, _)| name == "ONLY_CHECKS"));
        assert_eq!(
            spec.redactor.redact("ONLY_CHECKS-value"),
            "[secret ONLY_CHECKS]"
        );
        assert!(!format!("{spec:?}").contains("SEEN-value"));
    }
}
