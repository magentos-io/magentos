//! Harnesses the runner knows how to start without configuration, by the name
//! an agent declares as its `harness`.
//!
//! Each preset runs the harness headless in the worktree. None of them may push
//! or reach Magentos: the runner removes the token from their environment and
//! does both itself.

use std::collections::BTreeMap;

use crate::config::{HarnessConfig, InputMode, PromptVia};

/// The preset for `name`, if there is one.
pub fn preset(name: &str) -> Option<HarnessConfig> {
    let strings = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
    let harness = match name {
        // `--strict-mcp-config` with no `--mcp-config` drops the project's MCP
        // servers, the `magentos` one included: the runner holds the lease.
        // `--disallowedTools PowerShell` keeps the model on Bash, the only shell
        // `allow_args` covers: on Windows it would otherwise run `git commit`
        // through PowerShell and be refused.
        "claude-code" | "claude" => HarnessConfig {
            command: strings(&[
                "claude",
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "acceptEdits",
                "--strict-mcp-config",
                "--disallowedTools",
                "PowerShell",
            ]),
            model_args: strings(&["--model", "{model}"]),
            allow_args: strings(&["--allowedTools", "Bash({command}:*)"]),
            // A discussion only reads: the tool set itself is cut, not asked.
            read_only_args: strings(&["--tools", "Read,Grep,Glob"]),
            prompt_via: PromptVia::Stdin,
            env: BTreeMap::new(),
            // Claude Code reads skills from here; the others have no preset
            // folder, so a host that wants them says where.
            skills_dir: Some(".claude/skills".to_owned()),
            input: InputMode::StreamJson,
        },
        // The sandbox lets Codex write the worktree but not the repository's
        // shared `.git`, so the runner commits what it leaves.
        "codex" | "codex-cli" => HarnessConfig {
            command: strings(&["codex", "exec", "--sandbox", "workspace-write", "{prompt}"]),
            model_args: strings(&["--model", "{model}"]),
            allow_args: Vec::new(),
            read_only_args: Vec::new(),
            prompt_via: PromptVia::Arg,
            env: BTreeMap::new(),
            skills_dir: None,
            input: InputMode::NextRound,
        },
        "opencode" => HarnessConfig {
            command: strings(&["opencode", "run", "{prompt}"]),
            model_args: strings(&["--model", "{model}"]),
            allow_args: Vec::new(),
            read_only_args: Vec::new(),
            prompt_via: PromptVia::Arg,
            env: BTreeMap::new(),
            skills_dir: None,
            input: InputMode::NextRound,
        },
        _ => return None,
    };
    Some(harness)
}

/// Names that have a preset, for messages.
pub const PRESET_NAMES: [&str; 3] = ["claude-code", "codex", "opencode"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_preset_exists_and_takes_the_prompt() {
        for name in PRESET_NAMES {
            let harness = preset(name).unwrap();
            assert!(
                harness.input == InputMode::StreamJson
                    || harness.command.iter().any(|arg| arg == "{prompt}"),
                "{name}"
            );
            assert!(
                !harness.command.iter().any(|arg| arg.contains("push")),
                "{name}"
            );
        }
        assert_eq!(preset("unknown"), None);
    }
}
