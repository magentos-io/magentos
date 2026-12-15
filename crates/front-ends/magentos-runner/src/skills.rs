//! Skills: writing the ones a task's agent receives into its worktree.
//!
//! The control plane hands over approved skills (docs/SKILLS.md); the host
//! decides whether a harness gets them, with `skills_dir` in its profile
//! (docs/adr/0006). The runner writes plain files and runs nothing in them,
//! and keeps them out of Git, so the agent cannot commit them as its change.

use std::path::{Component, Path, PathBuf};

use magentos_contracts::{TaskSkill, validate_skill_name};

use crate::git::git;

/// Why skills could not be written.
#[derive(Debug, thiserror::Error)]
pub enum SkillsError {
    /// The directory the host named leaves the worktree.
    #[error("skills_dir `{0}` must be a relative path inside the worktree")]
    Directory(String),
    /// A skill's name is not one a folder may carry.
    #[error("the skill name `{0}` is not valid")]
    Name(String),
    /// A file could not be written.
    #[error("cannot write {path}: {source}")]
    Write {
        /// The file.
        path: PathBuf,
        /// What failed.
        source: std::io::Error,
    },
    /// Git could not say where to exclude them.
    #[error("cannot exclude the skills from Git: {0}")]
    Exclude(String),
}

/// Writes `skills` as `<worktree>/<dir>/<name>/SKILL.md`, and has Git ignore
/// `<dir>` in this worktree only. Returns the files written.
pub async fn install(
    worktree: &Path,
    dir: &str,
    skills: &[TaskSkill],
) -> Result<Vec<PathBuf>, SkillsError> {
    let relative = Path::new(dir);
    if dir.is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(SkillsError::Directory(dir.to_owned()));
    }
    let mut written = Vec::new();
    for skill in skills {
        // A name comes from the server and becomes a folder: check it anyway.
        validate_skill_name(&skill.name).map_err(|_| SkillsError::Name(skill.name.clone()))?;
        let folder = worktree.join(relative).join(&skill.name);
        let file = folder.join("SKILL.md");
        tokio::fs::create_dir_all(&folder)
            .await
            .map_err(|source| SkillsError::Write {
                path: folder.clone(),
                source,
            })?;
        tokio::fs::write(&file, &skill.body)
            .await
            .map_err(|source| SkillsError::Write {
                path: file.clone(),
                source,
            })?;
        written.push(file);
    }
    if !written.is_empty() {
        exclude(worktree, dir).await?;
    }
    Ok(written)
}

/// Adds `dir` to the worktree's own `info/exclude`, once.
async fn exclude(worktree: &Path, dir: &str) -> Result<(), SkillsError> {
    let path = git(
        worktree,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    )
    .await
    .map_err(|error| SkillsError::Exclude(error.to_string()))?;
    let path = PathBuf::from(path.trim());
    let line = format!("/{}/", dir.trim_matches('/'));
    let existing = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    if existing.lines().any(|held| held == line) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| SkillsError::Exclude(error.to_string()))?;
    }
    let separator = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    tokio::fs::write(&path, format!("{existing}{separator}{line}\n"))
        .await
        .map_err(|error| SkillsError::Exclude(error.to_string()))
}

#[cfg(test)]
mod tests {
    use magentos_contracts::SkillScope;

    use super::*;

    /// A scratch directory, removed when dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("magentos-skills-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn skill(name: &str) -> TaskSkill {
        TaskSkill {
            name: name.to_owned(),
            version: 1,
            content_hash: "h".to_owned(),
            body: format!("---\nname: {name}\ndescription: d\n---\nbody\n"),
            scope: SkillScope::Project,
        }
    }

    #[tokio::test]
    async fn writes_each_skill_into_its_folder_and_keeps_git_from_seeing_them() {
        let temp = Temp::new();
        git(temp.0.as_path(), &["init", "-q"]).await.unwrap();
        let files = install(
            temp.0.as_path(),
            ".claude/skills",
            &[skill("review"), skill("style")],
        )
        .await
        .unwrap();
        assert_eq!(files.len(), 2);
        assert!(
            temp.0
                .as_path()
                .join(".claude/skills/review/SKILL.md")
                .is_file()
        );
        let status = git(temp.0.as_path(), &["status", "--porcelain"])
            .await
            .unwrap();
        assert!(status.trim().is_empty(), "skills stay out of Git: {status}");
        // A second install writes the exclusion once.
        install(temp.0.as_path(), ".claude/skills", &[skill("review")])
            .await
            .unwrap();
        let exclude = std::fs::read_to_string(temp.0.as_path().join(".git/info/exclude")).unwrap();
        assert_eq!(exclude.matches("/.claude/skills/").count(), 1);
    }

    #[tokio::test]
    async fn refuses_a_directory_or_a_name_that_leaves_the_worktree() {
        let temp = Temp::new();
        for dir in ["", "/etc", "../out", "a/../../b"] {
            assert!(matches!(
                install(temp.0.as_path(), dir, &[skill("review")]).await,
                Err(SkillsError::Directory(_))
            ));
        }
        let mut bad = skill("review");
        bad.name = "../review".to_owned();
        assert!(matches!(
            install(temp.0.as_path(), ".claude/skills", &[bad]).await,
            Err(SkillsError::Name(_))
        ));
    }
}
