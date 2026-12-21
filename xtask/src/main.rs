//! Repository tasks, run with `cargo xtask <task>`.
//!
//! `check` runs what AGENTS.md asks before a commit, in the order CI runs it,
//! and stops at the first failure so the fix starts from one clear error.
//!
//! Each step prints only its warnings and errors: a coding agent reads every
//! line it is shown, and a full build log would be resent on each later turn.

mod docs;
mod layers;
mod review;

use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

const USAGE: &str = "usage: cargo xtask check [--no-test] [--web | --no-web] [--verbose]
                         [--allow-weakened-tests]
       cargo xtask docs <command>

  check      fmt, clippy (with the tui, runner, and console features), the
             architecture test, the workspace tests, the Compose file, and
             the web console when web/ changed on this branch
  --no-test  skip the tests that need PostgreSQL (DATABASE_URL)
  --web      always check web/;  --no-web  never
  --verbose  print each step's full output, not only its warnings and errors
  --allow-weakened-tests
             accept a removed assertion or a skipped test the review step
             would fail on, once a human has read it

  docs       the architecture of Magentos, extracted from the working tree
             (run `cargo xtask docs` for its commands)";

/// The opt-in features, all on in one run. Cargo resolves the features of
/// the dependencies once per invocation: a separate `--package magentos-api
/// --features console` would resolve tokio, libc, ring, and some hundred
/// others differently and compile them all again. CI's `features` job checks
/// the packages without them (docs/adr/0013-build-strategy.md).
const ALL_FEATURES: &str = "magentos-cli/tui,magentos-cli/runner,magentos-api/console";

/// Lines shown after each warning or error, where the file and line sit.
const CONTEXT_LINES: usize = 6;
/// Lines shown at most per step; the rest are counted, not printed.
const MAX_LINES: usize = 100;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("check") => check_command(args),
        Some("docs") => docs::run(args),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn check_command(args: impl Iterator<Item = String>) -> ExitCode {
    let mut options = Options {
        tests: true,
        web: None,
        verbose: false,
        allow_weakened_tests: false,
    };
    for arg in args {
        match arg.as_str() {
            "--no-test" => options.tests = false,
            "--web" => options.web = Some(true),
            "--no-web" => options.web = Some(false),
            "--verbose" => options.verbose = true,
            "--allow-weakened-tests" => options.allow_weakened_tests = true,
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
    verbose: bool,
    allow_weakened_tests: bool,
}

fn check(options: &Options) -> ExitCode {
    let root = workspace_root();
    let web = options.web.unwrap_or_else(|| web_changed(&root));
    let mut steps = vec![
        cargo(&["fmt", "--check"]),
        cargo(&[
            "clippy",
            "--workspace",
            "--features",
            ALL_FEATURES,
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
    ];
    if options.tests {
        // The workspace tests include the architecture test.
        steps.push(cargo(&[
            "test",
            "--workspace",
            "--features",
            ALL_FEATURES,
            "--locked",
        ]));
    } else {
        steps.push(cargo(&["test", "--package", "xtask", "--locked"]));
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

    // First: it is quick, and a weakened test should stop the check before the
    // slow steps, not after them.
    if !review::run(&root, options.allow_weakened_tests) {
        eprintln!("\nxtask: failed: a test was weakened");
        return ExitCode::FAILURE;
    }
    for step in &steps {
        if !step.run(&root, options.verbose) {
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

    fn run(&self, root: &Path, verbose: bool) -> bool {
        println!("\nxtask: {}", self.display());
        let dir = self
            .dir
            .map_or_else(|| root.to_path_buf(), |dir| root.join(dir));
        let mut command = Command::new(&self.program);
        command.args(&self.args).current_dir(dir);
        if verbose {
            return command.status().is_ok_and(|status| status.success());
        }
        run_filtered(command).unwrap_or_else(|error| {
            eprintln!("xtask: cannot run {}: {error}", self.display());
            false
        })
    }
}

/// Runs `command` with stdout and stderr merged in order, printing only what
/// [`OutputFilter`] keeps.
fn run_filtered(mut command: Command) -> io::Result<bool> {
    let (reader, writer) = io::pipe()?;
    command.stdout(writer.try_clone()?).stderr(writer);
    let mut child = command.spawn()?;
    // The command holds copies of the write end; the read below ends only
    // once every copy is closed.
    drop(command);
    let mut filter = OutputFilter::default();
    let mut out = io::stdout().lock();
    for line in BufReader::new(reader).split(b'\n') {
        let line = String::from_utf8_lossy(&line?).trim_end().to_owned();
        if filter.keep(&line) {
            writeln!(out, "{line}")?;
        }
    }
    if filter.hidden > 0 {
        writeln!(
            out,
            "xtask: {} more lines hidden; run the step above on its own to see them",
            filter.hidden
        )?;
    }
    Ok(child.wait()?.success())
}

/// Keeps warning and error lines with the [`CONTEXT_LINES`] that follow them,
/// up to [`MAX_LINES`].
#[derive(Default)]
struct OutputFilter {
    context: usize,
    shown: usize,
    hidden: usize,
}

impl OutputFilter {
    fn keep(&mut self, line: &str) -> bool {
        if is_problem(line) {
            self.context = CONTEXT_LINES;
        } else if self.context > 0 {
            self.context -= 1;
        } else {
            return false;
        }
        if self.shown == MAX_LINES {
            self.hidden += 1;
            return false;
        }
        self.shown += 1;
        true
    }
}

/// A warning, an error, a failed test, or a panic, from cargo, rustc, clippy,
/// rustfmt, npm, TypeScript, ESLint, or Vitest.
fn is_problem(line: &str) -> bool {
    // A passing test named after errors is not one.
    if line.ends_with("... ok") || line.ends_with("... ignored") {
        return false;
    }
    let lower = line.to_lowercase();
    has_word(&lower, "warning")
        || has_word(&lower, "error")
        || line.contains("FAILED")
        || has_word(line, "FAIL")
        || line.contains("panicked")
        || line.starts_with("Diff in ")
}

fn has_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(is_word)
            && !text[at + word.len()..].chars().next().is_some_and(is_word)
    })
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level below the workspace root");
    PathBuf::from(upper_drive_letter(&root.to_string_lossy()))
}

/// `c:\repo` becomes `C:\repo`. The manifest path is frozen at compile time and
/// keeps the drive letter's case from wherever cargo was started (VS Code
/// passes `c:`). Vitest then loads its own modules under two spellings of the
/// same path and fails every suite with "failed to find the current suite".
fn upper_drive_letter(path: &str) -> String {
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_lowercase() => {
            format!("{}{}", letter.to_ascii_uppercase(), &path[1..])
        }
        _ => path.to_owned(),
    }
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

/// Where this branch left main, and a label for reports. Without a main the
/// base is HEAD, so only uncommitted changes count.
fn base_revision(root: &Path) -> (String, String) {
    ["main", "origin/main"]
        .iter()
        .find_map(|main| {
            git(root, &["merge-base", "HEAD", main]).map(|sha| {
                let sha = sha.trim().to_owned();
                let label = format!("{main} ({})", sha.get(..9).unwrap_or(&sha));
                (sha, label)
            })
        })
        .unwrap_or_else(|| ("HEAD".to_owned(), "HEAD (no main found)".to_owned()))
}

/// Whether this branch or the working tree touches web/, compared with where
/// the branch left main.
fn web_changed(root: &Path) -> bool {
    let (base, _) = base_revision(root);
    let committed = git(root, &["diff", "--name-only", &base, "--", "web"]).unwrap_or_default();
    let pending = git(root, &["status", "--porcelain", "--", "web"]).unwrap_or_default();
    !committed.trim().is_empty() || !pending.trim().is_empty()
}

/// `cargo test` rewrites web/src/gen and docs/events; CI fails when the result
/// is not committed.
fn report_generated_types(root: &Path) {
    for generated in [
        "web/src/gen",
        "docs/events",
        "crates/analytics/magentos-analytics/tests/golden",
    ] {
        let pending = git(root, &["status", "--porcelain", "--", generated]).unwrap_or_default();
        if !pending.trim().is_empty() {
            println!(
                "\nxtask: {generated} differs from the last commit; commit it with the contract change:\n{pending}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CONTEXT_LINES, MAX_LINES, OutputFilter, is_problem};

    fn kept(output: &str) -> Vec<&str> {
        let mut filter = OutputFilter::default();
        output.lines().filter(|line| filter.keep(line)).collect()
    }

    #[test]
    fn keeps_a_clippy_error_with_its_location() {
        let output = "   Compiling magentos-api v0.1.0\n\
                      error: unused variable: `x`\n\
                      \x20 --> crates/server/magentos-api/src/lib.rs:3:9\n\
                      \x20  |\n\
                      3 |     let x = 1;\n\
                      \x20   Checking magentos-cli v0.1.0";
        let lines = kept(output);
        assert_eq!(lines.first(), Some(&"error: unused variable: `x`"));
        assert!(lines.iter().any(|line| line.contains("lib.rs:3:9")));
        assert!(!lines.iter().any(|line| line.contains("Compiling")));
    }

    #[test]
    fn keeps_failed_tests_and_panics_but_not_passing_ones() {
        assert!(is_problem("test storage::lease_expires ... FAILED"));
        assert!(is_problem("thread 'x' panicked at src/lib.rs:4:5:"));
        assert!(is_problem("test result: FAILED. 3 passed; 1 failed"));
        assert!(is_problem("src/a.ts(3,5): error TS2322: Type 'x'"));
        assert!(is_problem(" FAIL  src/app.test.tsx > renders"));
        assert!(!is_problem("test contracts::error_envelope ... ok"));
        assert!(!is_problem("test api::error ... ok"));
        assert!(!is_problem("test result: ok. 12 passed; 0 failed"));
        assert!(!is_problem("   Compiling magentos-errors v0.1.0"));
    }

    #[test]
    fn context_stops_after_its_lines() {
        let mut output = String::from("warning: unused import\n");
        for n in 0..CONTEXT_LINES + 3 {
            output.push_str(&format!("line {n}\n"));
        }
        assert_eq!(kept(&output).len(), 1 + CONTEXT_LINES);
    }

    #[test]
    fn caps_the_lines_and_counts_the_rest() {
        let output = "error: boom\n".repeat(MAX_LINES + 5);
        let mut filter = OutputFilter::default();
        let shown = output.lines().filter(|line| filter.keep(line)).count();
        assert_eq!(shown, MAX_LINES);
        assert_eq!(filter.hidden, 5);
    }
}
