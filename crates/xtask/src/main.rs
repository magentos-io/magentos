//! Repository tasks, run with `cargo xtask <task>`.
//!
//! `check` runs what AGENTS.md asks before a commit, in the order CI runs it,
//! and stops at the first failure so the fix starts from one clear error.

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

const USAGE: &str = "usage: cargo xtask check [--no-test] [--web | --no-web]

  check      fmt, clippy (with the tui and console features), the
             architecture test, the workspace tests, the Compose file, and
             the web console when web/ changed on this branch
  --no-test  skip the tests that need PostgreSQL (DATABASE_URL)
  --web      always check web/;  --no-web  never";

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    if args.next().as_deref() != Some("check") {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut options = Options {
        tests: true,
        web: None,
    };
    for arg in args {
        match arg.as_str() {
            "--no-test" => options.tests = false,
            "--web" => options.web = Some(true),
            "--no-web" => options.web = Some(false),
            _ => {
                eprintln!("unknown option {arg}\n\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    check(&options)
}

struct Options {
    tests: bool,
    web: Option<bool>,
}

fn check(options: &Options) -> ExitCode {
    let root = workspace_root();
    let web = options.web.unwrap_or_else(|| web_changed(&root));
    let mut steps = vec![
        cargo(&["fmt", "--check"]),
        cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
        cargo(&[
            "clippy",
            "--package",
            "magentos-cli",
            "--features",
            "tui",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
        cargo(&[
            "clippy",
            "--package",
            "magentos-api",
            "--features",
            "console",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
        cargo(&["test", "--package", "xtask", "--locked"]),
    ];
    if options.tests {
        steps.extend([
            cargo(&["test", "--workspace", "--locked"]),
            cargo(&[
                "test",
                "--package",
                "magentos-cli",
                "--features",
                "tui",
                "--locked",
            ]),
            cargo(&[
                "test",
                "--package",
                "magentos-api",
                "--features",
                "console",
                "--lib",
                "console",
                "--locked",
            ]),
        ]);
    }
    if on_path("docker") {
        steps.push(Step::new("docker", &["compose", "config", "--quiet"]));
    } else {
        println!("xtask: docker is not installed, skipping `docker compose config`");
    }
    if web {
        for script in ["lint", "typecheck", "test", "build"] {
            steps.push(npm(&["run", script]).current_dir("web"));
        }
    } else {
        println!(
            "xtask: web/ is unchanged on this branch, skipping the web console (--web to force)"
        );
    }

    for step in &steps {
        if !step.run(&root) {
            eprintln!("\nxtask: failed: {}", step.display());
            return ExitCode::FAILURE;
        }
    }
    report_generated_types(&root);
    if !options.tests {
        println!("xtask: tests skipped (--no-test); CI still runs them");
    }
    println!("\nxtask: all checks passed");
    ExitCode::SUCCESS
}

/// One command of the check.
struct Step {
    program: String,
    args: Vec<String>,
    dir: Option<&'static str>,
}

impl Step {
    fn new(program: &str, args: &[&str]) -> Self {
        Self {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            dir: None,
        }
    }

    fn current_dir(mut self, dir: &'static str) -> Self {
        self.dir = Some(dir);
        self
    }

    fn display(&self) -> String {
        let mut line = String::new();
        if let Some(dir) = self.dir {
            line.push_str(&format!("(in {dir}) "));
        }
        let program = Path::new(&self.program).file_stem().map_or_else(
            || self.program.clone(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        line.push_str(&program);
        for arg in &self.args {
            line.push(' ');
            line.push_str(arg);
        }
        line
    }

    fn run(&self, root: &Path) -> bool {
        println!("\nxtask: {}", self.display());
        let dir = self
            .dir
            .map_or_else(|| root.to_path_buf(), |dir| root.join(dir));
        Command::new(&self.program)
            .args(&self.args)
            .current_dir(dir)
            .status()
            .is_ok_and(|status| status.success())
    }
}

fn cargo(args: &[&str]) -> Step {
    Step::new(
        &env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()),
        args,
    )
}

/// npm is a batch script on Windows, which `Command` cannot start by its bare name.
fn npm(args: &[&str]) -> Step {
    Step::new(if cfg!(windows) { "npm.cmd" } else { "npm" }, args)
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/xtask sits two levels below the workspace root")
        .to_path_buf()
}

fn on_path(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether this branch or the working tree touches web/, compared with where
/// the branch left main.
fn web_changed(root: &Path) -> bool {
    let base = ["main", "origin/main"]
        .iter()
        .find_map(|main| git(root, &["merge-base", "HEAD", main]))
        .map_or_else(|| "HEAD".to_owned(), |sha| sha.trim().to_owned());
    let committed = git(root, &["diff", "--name-only", &base, "--", "web"]).unwrap_or_default();
    let pending = git(root, &["status", "--porcelain", "--", "web"]).unwrap_or_default();
    !committed.trim().is_empty() || !pending.trim().is_empty()
}

/// `cargo test` rewrites web/src/gen; CI fails when the result is not committed.
fn report_generated_types(root: &Path) {
    let pending = git(root, &["status", "--porcelain", "--", "web/src/gen"]).unwrap_or_default();
    if !pending.trim().is_empty() {
        println!(
            "\nxtask: web/src/gen differs from the last commit; commit it with the contract change:\n{pending}"
        );
    }
}
