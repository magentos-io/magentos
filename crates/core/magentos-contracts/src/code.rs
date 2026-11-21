//! Reading a repository's code through its Git host: directory listings and
//! file contents at a commit.

use serde::{Deserialize, Serialize};

use crate::{RepositoryId, ValidationError};

/// Longest repository path the API accepts, in bytes.
pub const MAX_CODE_PATH_LENGTH: usize = 1024;
/// Largest file the API returns as text. A larger file is listed, not read.
pub const MAX_CODE_FILE_BYTES: u64 = 1024 * 1024;

/// What a directory entry is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum CodeEntryKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// A symbolic link. It is listed but never followed.
    Symlink,
    /// A submodule. It is listed but never entered.
    Submodule,
}

/// Where to read: a path inside the repository, at a branch or commit.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CodeQuery {
    /// Path from the repository root, without a leading slash. Empty reads
    /// the root directory.
    #[serde(default)]
    pub path: String,
    /// A branch name or a full commit SHA. The repository's default branch
    /// when absent. The answer names the commit it resolved to, and a client
    /// that keeps browsing sends that commit back so every page describes the
    /// same tree.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
}

/// One entry of a directory.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CodeEntryResponse {
    /// Name inside its directory.
    pub name: String,
    /// Path from the repository root.
    pub path: String,
    /// What the entry is.
    pub kind: CodeEntryKind,
    /// Size in bytes; absent for directories and submodules.
    pub size: Option<u64>,
    /// The host's object id for the entry.
    pub sha: String,
}

/// A directory of a repository at one commit.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CodeTreeResponse {
    /// Repository read.
    pub repository_id: RepositoryId,
    /// Commit the directory was read at, in lower case.
    pub commit_sha: String,
    /// Path of the directory; empty for the root.
    pub path: String,
    /// Directories first, then files, each by name.
    pub entries: Vec<CodeEntryResponse>,
    /// Whether the host left entries out because the directory is too large.
    #[serde(default)]
    pub truncated: bool,
}

/// Why a file's content is not in the answer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum CodeOmitted {
    /// The file is not UTF-8 text.
    Binary,
    /// The file is larger than [`MAX_CODE_FILE_BYTES`].
    TooLarge,
}

/// A file of a repository at one commit.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CodeFileResponse {
    /// Repository read.
    pub repository_id: RepositoryId,
    /// Commit the file was read at, in lower case.
    pub commit_sha: String,
    /// Path from the repository root.
    pub path: String,
    /// The host's object id for the file.
    pub sha: String,
    /// Size in bytes.
    pub size: u64,
    /// The file as UTF-8 text; absent when `omitted` says why.
    pub content: Option<String>,
    /// Why `content` is absent.
    pub omitted: Option<CodeOmitted>,
}

/// Validates a path inside a repository.
///
/// The path is sent to the Git host as URL segments, so it must name a place
/// inside the repository: no leading or trailing slash, no empty, `.`, or `..`
/// segment, no backslash, and no control character. The empty path is the root.
pub fn validate_code_path(path: &str) -> Result<(), ValidationError> {
    if path.is_empty() {
        return Ok(());
    }
    let valid = path.len() <= MAX_CODE_PATH_LENGTH
        && !path
            .chars()
            .any(|character| character.is_control() || character == '\\')
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if valid {
        Ok(())
    } else {
        Err(ValidationError::InvalidRepositoryPath)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_CODE_PATH_LENGTH, validate_code_path};
    use crate::ValidationError;

    #[test]
    fn paths_inside_the_repository_are_accepted() {
        for path in [
            "",
            "README.md",
            "src/lib.rs",
            "a/b/c/d.txt",
            ".github/workflows/ci.yml",
            "dir with spaces/file name.rs",
            "dots..in..names.txt",
            "unicode/é.rs",
        ] {
            assert_eq!(validate_code_path(path), Ok(()), "{path}");
        }
    }

    #[test]
    fn paths_that_leave_or_confuse_the_repository_are_refused() {
        let too_long = "a".repeat(MAX_CODE_PATH_LENGTH + 1);
        for path in [
            "/etc/passwd",
            "src/",
            "src//lib.rs",
            "../secret",
            "src/../../secret",
            "src/./lib.rs",
            "./src",
            "src\\lib.rs",
            "src/\u{0}lib.rs",
            "src/\nlib.rs",
            too_long.as_str(),
        ] {
            assert_eq!(
                validate_code_path(path),
                Err(ValidationError::InvalidRepositoryPath),
                "{path:?}"
            );
        }
    }
}
