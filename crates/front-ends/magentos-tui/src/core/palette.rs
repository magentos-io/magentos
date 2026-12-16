//! What the command line understands, and how `tab` completes it.

/// The palette's commands; each view is also a command, by its name.
pub const COMMANDS: [&str; 32] = [
    "all",
    "answer",
    "approve",
    "connect",
    "connect-browser",
    "delegation",
    "delete",
    "depend",
    "disable",
    "filter",
    "grant",
    "help",
    "import",
    "new",
    "open",
    "project",
    "quit",
    "reconnect",
    "refresh",
    "reject",
    "release",
    "repo",
    "requeue",
    "retry",
    "revoke",
    "tag",
    "task",
    "undepend",
    "untag",
    "wait",
    "repository",
    "report",
];

/// Commands that take an argument, so completing one adds a space.
const TAKE_ARGUMENT: [&str; 14] = [
    "answer",
    "delegation",
    "depend",
    "filter",
    "grant",
    "open",
    "project",
    "repo",
    "repository",
    "revoke",
    "tag",
    "task",
    "undepend",
    "untag",
];

/// What `tab` makes of `text`: the text completed as far as the candidates
/// agree, and the candidates still open when they disagree.
pub fn complete<'a>(
    text: &str,
    commands: impl IntoIterator<Item = &'a str>,
    projects: &[&str],
    repositories: &[&str],
) -> (String, Vec<String>) {
    let (head, argument) = match text.split_once(' ') {
        Some((name, argument)) => (Some(name), argument),
        None => (None, text),
    };
    let (prefix, candidates): (String, Vec<&str>) = match head {
        None => (String::new(), commands.into_iter().collect()),
        Some("project") => ("project ".to_owned(), projects.to_vec()),
        Some("repo" | "repository") => (
            format!("{} ", head.unwrap_or_default()),
            repositories.to_vec(),
        ),
        Some(_) => return (text.to_owned(), Vec::new()),
    };
    let lowered = argument.to_lowercase();
    let mut matching: Vec<&str> = candidates
        .into_iter()
        .filter(|candidate| candidate.to_lowercase().starts_with(&lowered))
        .collect();
    matching.sort_unstable();
    matching.dedup();
    match matching.as_slice() {
        [] => (text.to_owned(), Vec::new()),
        [only] => {
            let space = if head.is_none() && TAKE_ARGUMENT.contains(only) {
                " "
            } else {
                ""
            };
            (format!("{prefix}{only}{space}"), Vec::new())
        }
        several => {
            let common = several[1..].iter().fold(several[0], |common, candidate| {
                let shared = common
                    .char_indices()
                    .zip(candidate.chars())
                    .take_while(|((_, a), b)| a.eq_ignore_ascii_case(b))
                    .last()
                    .map_or(0, |((index, a), _)| index + a.len_utf8());
                &common[..shared]
            });
            let completed = if common.len() > argument.len() {
                format!("{prefix}{common}")
            } else {
                text.to_owned()
            };
            (
                completed,
                several
                    .iter()
                    .map(|candidate| (*candidate).to_owned())
                    .collect(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, complete};

    fn commands() -> impl Iterator<Item = &'static str> {
        COMMANDS.into_iter().chain(["home", "tasks", "queues"])
    }

    #[test]
    fn a_unique_command_completes_with_a_space_when_it_takes_an_argument() {
        assert_eq!(complete("imp", commands(), &[], &[]).0, "import");
        assert_eq!(complete("proj", commands(), &[], &[]).0, "project ");
        assert_eq!(complete("QUE", commands(), &[], &[]).0, "queues");
    }

    #[test]
    fn several_candidates_complete_as_far_as_they_agree_and_are_listed() {
        let (text, open) = complete("re", commands(), &[], &[]);
        assert_eq!(text, "re");
        assert!(open.contains(&"requeue".to_owned()) && open.contains(&"report".to_owned()));

        let (text, open) = complete("rep", commands(), &[], &[]);
        assert_eq!(text, "repo");
        assert_eq!(open, ["repo", "report", "repository"]);
    }

    #[test]
    fn projects_and_repositories_complete_by_name() {
        let projects = ["acme", "acme-labs", "globex"];
        assert_eq!(
            complete("project g", commands(), &projects, &[]).0,
            "project globex"
        );
        let (text, open) = complete("project a", commands(), &projects, &[]);
        assert_eq!(text, "project acme");
        assert_eq!(open.len(), 2);
        assert_eq!(complete("repo w", commands(), &[], &["web"]).0, "repo web");
        assert_eq!(
            complete("tag te", commands(), &[], &[]).0,
            "tag te",
            "tags are free text"
        );
    }
}
