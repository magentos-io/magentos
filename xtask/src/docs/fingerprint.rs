//! A fingerprint of every file the model is read from, so that the server
//! rebuilds it only when something changed, and the viewer knows when to ask.
//!
//! It hashes each file's path, size and modification time, not its content:
//! the explorer polls it every couple of seconds.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Folders of the workspace the model reads, and single files.
const FOLDERS: [&str; 4] = ["crates", "docs", "docker", "xtask/tests"];
const FILES: [&str; 3] = ["Cargo.toml", "compose.yaml", "Dockerfile"];
/// Folders that hold output or other people's code, never input.
const SKIPPED: [&str; 4] = ["target", "node_modules", ".git", "dist"];

/// The fingerprint of the tree under `root`.
pub fn of(root: &Path) -> String {
    let mut files: Vec<PathBuf> = FILES.iter().map(|file| root.join(file)).collect();
    for folder in FOLDERS {
        walk(&root.join(folder), &mut files);
    }
    files.sort();
    let mut hasher = DefaultHasher::new();
    for path in &files {
        let Ok(metadata) = fs::metadata(path) else {
            continue;
        };
        path.strip_prefix(root).unwrap_or(path).hash(&mut hasher);
        metadata.len().hash(&mut hasher);
        metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos())
            .hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            let skipped = path
                .file_name()
                .is_some_and(|name| SKIPPED.iter().any(|skip| name == *skip));
            if !skipped {
                walk(&path, files);
            }
        } else {
            files.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use super::*;

    /// A scratch tree, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("magentos-xtask-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("crates/core/a/src")).unwrap();
            fs::create_dir_all(path.join("docs")).unwrap();
            fs::create_dir_all(path.join("target/debug")).unwrap();
            fs::write(path.join("compose.yaml"), "services: {}\n").unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn it_is_stable_while_nothing_changes() {
        let scratch = Scratch::new("stable");
        assert_eq!(of(&scratch.0), of(&scratch.0));
        assert_eq!(of(&scratch.0).len(), 16);
    }

    #[test]
    fn it_changes_when_an_input_is_edited_added_or_removed() {
        let scratch = Scratch::new("changes");
        let source = scratch.0.join("crates/core/a/src/lib.rs");
        fs::write(&source, "fn a() {}\n").unwrap();
        let first = of(&scratch.0);

        thread::sleep(Duration::from_millis(20));
        fs::write(&source, "fn a() {}\nfn b() {}\n").unwrap();
        let edited = of(&scratch.0);
        assert_ne!(first, edited);

        fs::write(scratch.0.join("docs/NEW.md"), "x").unwrap();
        let added = of(&scratch.0);
        assert_ne!(edited, added);

        fs::remove_file(scratch.0.join("docs/NEW.md")).unwrap();
        assert_ne!(added, of(&scratch.0));
    }

    #[test]
    fn build_output_is_not_an_input() {
        let scratch = Scratch::new("target");
        let before = of(&scratch.0);
        fs::write(scratch.0.join("target/debug/out.rs"), "x").unwrap();
        assert_eq!(before, of(&scratch.0));
    }
}
