//! The review gate of `cargo xtask check`: what a human has to read, found from
//! the diff itself, so that no one depends on the author's own summary.
//!
//! It compares the working tree with where the branch left main and reports two
//! things, always on an explicit line so that silence is never ambiguous:
//!
//! - **Weakened tests** fail the check: an assertion or a test removed from a
//!   file without one added back, a test marked `#[ignore]`, `.skip`, `.only`,
//!   `.todo`. `--allow-weakened-tests` accepts them, loudly, once a human has
//!   looked.
//! - **Sensitive paths** (schema, credentials, secrets, policy, workflows,
//!   dependency locks) are listed as needing a human review. They do not fail.
//!
//! The scan is textual: it reads `git diff -U0` and counts lines, so it cannot
//! see a changed expected value, only a removed or disabled check.

use std::{collections::BTreeMap, path::Path};

use super::{base_revision, git};

/// Path prefixes whose changes a human must read, with the reason shown.
const SENSITIVE_PREFIXES: &[(&str, &str)] = &[
    ("migrations/", "database schema"),
    ("crates/identity/", "credentials and tokens"),
    (".github/workflows/", "CI and release"),
    (".claude/", "agent permissions and skills"),
    ("AGENTS.md", "rules the agents follow"),
];

/// Path fragments (lower case) with the same meaning.
const SENSITIVE_FRAGMENTS: &[(&str, &str)] = &[
    ("secret", "secrets"),
    ("credential", "credentials"),
    ("policy", "policy"),
    ("/auth", "authentication"),
];

/// File names whose change means new or updated dependencies.
const SENSITIVE_FILES: &[&str] = &["Cargo.lock", "package-lock.json"];

/// What the scan of one diff found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Findings {
    /// One line per weakened test, with the file and why.
    pub weakened: Vec<String>,
    /// One line per sensitive path, with why a human reads it.
    pub sensitive: Vec<String>,
}

/// Runs the scan against the branch base and prints the verdict. Returns false
/// when a test was weakened and `allow_weakened` is off.
pub fn run(root: &Path, allow_weakened: bool) -> bool {
    let (base, label) = base_revision(root);
    let Some(diff) = git(
        root,
        &[
            "-c",
            "core.quotepath=off",
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            &base,
        ],
    ) else {
        println!("\nxtask: review: NOT CHECKED, git could not produce the diff");
        return true;
    };
    let untracked = git(
        root,
        &[
            "-c",
            "core.quotepath=off",
            "ls-files",
            "--others",
            "--exclude-standard",
        ],
    )
    .unwrap_or_default();
    let mut findings = analyze(&diff);
    for path in untracked.lines() {
        if let Some(reason) = sensitive_reason(path) {
            findings.sensitive.push(format!("{path} ({reason}, new)"));
        }
    }
    report(&findings, &label, allow_weakened)
}

fn report(findings: &Findings, label: &str, allow_weakened: bool) -> bool {
    println!("\nxtask: review (changes since {label})");
    if findings.weakened.is_empty() {
        println!("  tests: no test weakened");
    } else {
        let verdict = if allow_weakened {
            "ACCEPTED by --allow-weakened-tests, a human must read these"
        } else {
            "FAILED, a human decides (--allow-weakened-tests to accept)"
        };
        println!("  tests: weakened, {verdict}");
        for line in &findings.weakened {
            println!("    - {line}");
        }
    }
    if findings.sensitive.is_empty() {
        println!("  human review: nothing sensitive touched");
    } else {
        println!("  human review required:");
        for line in &findings.sensitive {
            println!("    - {line}");
        }
    }
    findings.weakened.is_empty() || allow_weakened
}

/// Reads a `git diff -U0` and returns what it weakens and what is sensitive.
pub fn analyze(diff: &str) -> Findings {
    let mut files: BTreeMap<String, FileChange> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            // A deleted file has no new path: the `---` line named it.
            if path != "/dev/null" {
                current = Some(path.trim_start_matches("b/").to_owned());
            }
        } else if let Some(path) = line.strip_prefix("--- ") {
            if path != "/dev/null" {
                current = Some(path.trim_start_matches("a/").to_owned());
            }
        } else if line.starts_with("diff --git") {
            current = None;
        } else if let (Some(path), Some(kind)) = (&current, line.chars().next())
            && (kind == '+' || kind == '-')
        {
            let change = files.entry(path.clone()).or_default();
            change.touch(path, kind == '+', &line[1..]);
        }
    }
    // Paths with only a mode change or a rename have no hunk: the sensitive
    // check still wants them.
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/")
            && let Some((path, _)) = rest.split_once(" b/")
        {
            files.entry(path.to_owned()).or_default();
        }
    }

    let mut findings = Findings::default();
    for (path, change) in &files {
        if let Some(reason) = sensitive_reason(path) {
            findings.sensitive.push(format!("{path} ({reason})"));
        }
        let mut why = Vec::new();
        if change.assertions_removed > change.assertions_added {
            why.push(format!(
                "{} assertion(s) removed, {} added",
                change.assertions_removed, change.assertions_added
            ));
        }
        if change.tests_removed > change.tests_added {
            why.push(format!(
                "{} test(s) removed, {} added",
                change.tests_removed, change.tests_added
            ));
        }
        for disabled in &change.disabled {
            why.push(format!("disabled: {disabled}"));
        }
        if !why.is_empty() {
            findings
                .weakened
                .push(format!("{path}: {}", why.join("; ")));
        }
    }
    findings
}

fn sensitive_reason(path: &str) -> Option<&'static str> {
    let lower = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(path);
    SENSITIVE_PREFIXES
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map(|(_, reason)| *reason)
        .or_else(|| {
            SENSITIVE_FRAGMENTS
                .iter()
                .find(|(fragment, _)| lower.contains(fragment))
                .map(|(_, reason)| *reason)
        })
        .or_else(|| SENSITIVE_FILES.contains(&name).then_some("dependencies"))
}

/// The counts of one file's changed lines.
#[derive(Debug, Default)]
struct FileChange {
    assertions_added: usize,
    assertions_removed: usize,
    tests_added: usize,
    tests_removed: usize,
    disabled: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Script,
}

impl FileChange {
    fn touch(&mut self, path: &str, added: bool, text: &str) {
        let Some(language) = language_of(path) else {
            return;
        };
        let line = text.trim();
        if is_assertion(language, line) {
            if added {
                self.assertions_added += 1;
            } else {
                self.assertions_removed += 1;
            }
        }
        if is_test_start(language, line) {
            if added {
                self.tests_added += 1;
            } else {
                self.tests_removed += 1;
            }
        }
        if added && is_disabled(language, line) {
            self.disabled.push(line.to_owned());
        }
    }
}

/// Rust counts everywhere, because unit tests sit beside the code in `src/`
/// and an `assert!` line in a Rust file is a test line. Scripts count only in
/// test files: `expect(` is also a production call in some libraries.
fn language_of(path: &str) -> Option<Language> {
    let extension = path.rsplit('.').next()?;
    match extension {
        "rs" => Some(Language::Rust),
        "ts" | "tsx" | "js" | "jsx" | "mjs" => {
            let is_test = path.contains(".test.")
                || path.contains(".spec.")
                || path.contains("/__tests__/")
                || path.contains("/tests/")
                || path.contains("/e2e/");
            is_test.then_some(Language::Script)
        }
        _ => None,
    }
}

fn is_assertion(language: Language, line: &str) -> bool {
    match language {
        Language::Rust => {
            !line.starts_with("//")
                && !line.contains("debug_assert")
                && ["assert!(", "assert_eq!(", "assert_ne!(", "assert_matches!("]
                    .iter()
                    .any(|assertion| line.contains(assertion))
        }
        Language::Script => {
            !line.starts_with("//")
                && ["expect(", "expect.", "assert(", "assert."]
                    .iter()
                    .any(|assertion| line.contains(assertion))
        }
    }
}

fn is_test_start(language: Language, line: &str) -> bool {
    match language {
        Language::Rust => {
            line.starts_with("#[test]")
                || line.starts_with("#[tokio::test")
                || line.starts_with("#[sqlx::test")
        }
        Language::Script => ["it(", "test(", "it.each", "test.each"]
            .iter()
            .any(|start| line.starts_with(start)),
    }
}

fn is_disabled(language: Language, line: &str) -> bool {
    if line.starts_with("//") {
        return false;
    }
    match language {
        Language::Rust => line.contains("#[ignore"),
        Language::Script => [
            ".skip(",
            ".skip.",
            ".only(",
            ".only.",
            ".todo(",
            ".fixme(",
            "xit(",
            "xdescribe(",
        ]
        .iter()
        .any(|marker| line.contains(marker)),
    }
}

#[cfg(test)]
mod tests {
    use super::analyze;

    fn diff(path: &str, removed: &[&str], added: &[&str]) -> String {
        let mut text =
            format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n");
        for line in removed {
            text.push_str(&format!("-{line}\n"));
        }
        for line in added {
            text.push_str(&format!("+{line}\n"));
        }
        text
    }

    #[test]
    fn a_removed_rust_assertion_is_a_weakened_test() {
        let findings = analyze(&diff(
            "crates/server/magentos-api/tests/leases.rs",
            &["    assert_eq!(status, 200);"],
            &[],
        ));
        assert_eq!(findings.weakened.len(), 1);
        assert!(findings.weakened[0].contains("1 assertion(s) removed, 0 added"));
    }

    #[test]
    fn a_changed_assertion_is_not_weakened() {
        let findings = analyze(&diff(
            "crates/core/magentos-domain/src/lease.rs",
            &["    assert_eq!(lease.state, Held);"],
            &["    assert_eq!(lease.state, Active);"],
        ));
        assert!(findings.weakened.is_empty());
    }

    #[test]
    fn a_new_test_does_not_hide_a_removed_assertion_in_another_file() {
        let removed = diff("a/tests/old.rs", &["assert!(ok);"], &[]);
        let added = diff("a/tests/new.rs", &[], &["assert!(ok);", "assert!(ok);"]);
        let findings = analyze(&format!("{removed}{added}"));
        assert_eq!(findings.weakened.len(), 1);
        assert!(findings.weakened[0].starts_with("a/tests/old.rs"));
    }

    #[test]
    fn added_assertions_alone_are_fine() {
        let findings = analyze(&diff("a/tests/new.rs", &[], &["assert!(ok);"]));
        assert!(findings.weakened.is_empty());
    }

    #[test]
    fn ignore_skip_and_only_are_weakened() {
        let rust = analyze(&diff("src/lib.rs", &[], &["#[ignore]"]));
        let skip = analyze(&diff(
            "web/src/a.test.tsx",
            &[],
            &["it.skip('x', () => {})"],
        ));
        let only = analyze(&diff(
            "web/src/a.test.tsx",
            &[],
            &["describe.only('x', () => {})"],
        ));
        assert_eq!(rust.weakened.len(), 1);
        assert_eq!(skip.weakened.len(), 1);
        assert_eq!(only.weakened.len(), 1);
    }

    #[test]
    fn a_multi_line_assertion_counts_once_by_its_opening_line() {
        let before = ["expect(", "  screen.getByRole(\"switch\")", ").toBe(true);"];
        let after = [
            "expect(",
            "  screen.getByRole(\"switch\").getAttribute(\"aria-checked\")",
            ").toBe(\"true\");",
        ];
        let rewritten = analyze(&diff("web/src/a.test.tsx", &before, &after));
        assert!(rewritten.weakened.is_empty());
        let dropped = analyze(&diff("web/src/a.test.tsx", &before, &[]));
        assert!(dropped.weakened[0].contains("1 assertion(s) removed, 0 added"));
    }

    #[test]
    fn a_removed_test_is_weakened() {
        let findings = analyze(&diff("web/src/a.test.tsx", &["it('works', () => {"], &[]));
        assert!(findings.weakened[0].contains("1 test(s) removed"));
    }

    #[test]
    fn a_deleted_test_file_is_weakened() {
        let text = "diff --git a/web/src/a.test.ts b/web/src/a.test.ts\n\
                    deleted file mode 100644\n--- a/web/src/a.test.ts\n+++ /dev/null\n\
                    @@ -1,2 +0,0 @@\n-it('works', () => {\n-  expect(1).toBe(1);\n";
        let findings = analyze(text);
        assert_eq!(findings.weakened.len(), 1);
    }

    #[test]
    fn expect_outside_a_test_file_is_not_counted() {
        let findings = analyze(&diff("web/src/api.ts", &["const a = expect(b);"], &[]));
        assert!(findings.weakened.is_empty());
    }

    #[test]
    fn production_code_is_not_a_test() {
        let findings = analyze(&diff(
            "crates/server/magentos-storage/src/lib.rs",
            &["    debug_assert!(held);", "    let x = 1;"],
            &[],
        ));
        assert!(findings.weakened.is_empty());
    }

    #[test]
    fn sensitive_paths_are_listed_with_their_reason() {
        let text = [
            diff("migrations/0051_x.sql", &[], &["create table x();"]),
            diff(
                "crates/identity/magentos-identity/src/keys.rs",
                &[],
                &["let a = 1;"],
            ),
            diff("Cargo.lock", &[], &["name = \"x\""]),
            diff("web/src/features/setup/SetupPage.tsx", &[], &["a"]),
        ]
        .concat();
        let findings = analyze(&text);
        assert_eq!(findings.sensitive.len(), 3);
        assert!(
            findings
                .sensitive
                .iter()
                .any(|line| line.contains("database schema"))
        );
        assert!(
            findings
                .sensitive
                .iter()
                .any(|line| line.contains("dependencies"))
        );
    }

    #[test]
    fn an_empty_diff_finds_nothing() {
        assert_eq!(analyze(""), super::Findings::default());
    }
}
