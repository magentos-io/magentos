//! A change's diff as the lines the review screen scrolls through, and how
//! to jump between its files and hunks.

use magentos_contracts::ChangeDiffResponse;

/// What one line of the diff shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineKind {
    /// A file's header: its path, status, and counts.
    File,
    /// A hunk's `@@` header.
    Hunk,
    Added,
    Removed,
    Context,
    /// Something the host left out, such as a binary file's patch.
    Note,
}

/// One line of the diff.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
    /// Index of the file the line belongs to.
    pub file: usize,
}

/// Every line of `diff`, file by file.
pub fn lines(diff: &ChangeDiffResponse) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    for (file, changed) in diff.files.iter().enumerate() {
        lines.push(DiffLine {
            kind: LineKind::File,
            text: format!(
                "{}  {} +{} −{}",
                changed.path, changed.status, changed.additions, changed.deletions
            ),
            file,
        });
        let Some(patch) = &changed.patch else {
            lines.push(DiffLine {
                kind: LineKind::Note,
                text: "no patch: a binary or very large file".to_owned(),
                file,
            });
            continue;
        };
        for text in patch.lines() {
            let kind = match text.as_bytes().first() {
                Some(b'@') if text.starts_with("@@") => LineKind::Hunk,
                Some(b'+') => LineKind::Added,
                Some(b'-') => LineKind::Removed,
                _ => LineKind::Context,
            };
            lines.push(DiffLine {
                kind,
                text: text.to_owned(),
                file,
            });
        }
    }
    if diff.truncated {
        lines.push(DiffLine {
            kind: LineKind::Note,
            text: "the host left further files out; read the rest on the pull request".to_owned(),
            file: diff.files.len(),
        });
    }
    lines
}

/// The line to show first after jumping from `at` to the next (`forward`) or
/// previous line of `kind`: a file header, or a hunk or file header. Stays
/// at `at` when there is none.
pub fn jump(lines: &[DiffLine], at: usize, kind: LineKind, forward: bool) -> usize {
    let stops = |line: &DiffLine| match kind {
        LineKind::Hunk => matches!(line.kind, LineKind::Hunk | LineKind::File),
        kind => line.kind == kind,
    };
    let found = if forward {
        lines
            .iter()
            .enumerate()
            .skip(at + 1)
            .find(|(_, line)| stops(line))
    } else {
        lines
            .iter()
            .enumerate()
            .take(at)
            .rev()
            .find(|(_, line)| stops(line))
    };
    found.map_or(at, |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ChangeDiffResponse, ChangedFileResponse};

    use super::{LineKind, jump, lines};

    fn file(path: &str, patch: Option<&str>) -> ChangedFileResponse {
        ChangedFileResponse {
            path: path.to_owned(),
            status: "modified".to_owned(),
            additions: 1,
            deletions: 1,
            patch: patch.map(str::to_owned),
        }
    }

    fn diff() -> ChangeDiffResponse {
        ChangeDiffResponse {
            base_sha: "a".repeat(40),
            result_sha: "b".repeat(40),
            commits: Vec::new(),
            files: vec![
                file(
                    "src/a.rs",
                    Some("@@ -1 +1 @@\n-old\n+new\n@@ -9 +9 @@\n ctx"),
                ),
                file("logo.png", None),
            ],
            truncated: true,
        }
    }

    #[test]
    fn patches_become_typed_lines_under_their_file() {
        let lines = lines(&diff());
        let kinds: Vec<LineKind> = lines.iter().map(|line| line.kind).collect();

        assert_eq!(
            kinds,
            [
                LineKind::File,
                LineKind::Hunk,
                LineKind::Removed,
                LineKind::Added,
                LineKind::Hunk,
                LineKind::Context,
                LineKind::File,
                LineKind::Note,
                LineKind::Note,
            ]
        );
        assert_eq!(lines[0].text, "src/a.rs  modified +1 −1");
        assert_eq!(lines[6].file, 1);
    }

    #[test]
    fn jumps_stop_at_files_or_hunks_and_stay_put_past_the_ends() {
        let lines = lines(&diff());

        assert_eq!(jump(&lines, 0, LineKind::File, true), 6);
        assert_eq!(jump(&lines, 6, LineKind::File, true), 6);
        assert_eq!(jump(&lines, 6, LineKind::File, false), 0);
        assert_eq!(jump(&lines, 1, LineKind::Hunk, true), 4);
        assert_eq!(
            jump(&lines, 4, LineKind::Hunk, true),
            6,
            "a file starts a hunk"
        );
        assert_eq!(jump(&lines, 4, LineKind::Hunk, false), 1);
    }
}
