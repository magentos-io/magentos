//! Verification of a change: which tests and reviews it needs, and whether
//! the ones it has are enough.
//!
//! Two functions carry every rule, so storage, the worker, the API, and the
//! console's simulation all agree: [`plan`] says what to ask for, [`judge`]
//! says what the answers amount to.

use std::collections::BTreeMap;

/// Where a test ran.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Isolation {
    /// In a fresh container, destroyed afterwards.
    Container,
    /// In a worktree on the runner host.
    Worktree,
}

/// Who gave a review.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewerKind {
    /// An operator.
    Human,
    /// An enrolled agent.
    Agent,
}

/// The approvals a change has, by who gave them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ApprovalCount {
    /// Approvals from operators.
    pub humans: u32,
    /// Approvals from agent reviewers.
    pub agents: u32,
}

impl ApprovalCount {
    /// Approvals of both kinds.
    pub fn total(self) -> u32 {
        self.humans.saturating_add(self.agents)
    }
}

/// Counts the approvals that stand: those of the change's current commit, a
/// reviewer's last review only, and never the author's own.
pub fn count_approvals(
    author: Option<&str>,
    current_commit: &str,
    reviews: &[Review],
) -> ApprovalCount {
    let mut latest: BTreeMap<&str, &Review> = BTreeMap::new();
    for review in reviews {
        if review.commit_sha == current_commit && Some(review.reviewer.as_str()) != author {
            latest.insert(review.reviewer.as_str(), review);
        }
    }
    let of_kind = |kind| {
        u32::try_from(
            latest
                .values()
                .filter(|review| review.approved && review.kind == kind)
                .count(),
        )
        .unwrap_or(u32::MAX)
    };
    ApprovalCount {
        humans: of_kind(ReviewerKind::Human),
        agents: of_kind(ReviewerKind::Agent),
    }
}

/// The sizes a scope chooses. Lower scopes may only tighten them, see
/// [`Settings::tighten`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    /// Agent reviewers to ask for.
    pub agent_reviewers: u8,
    /// Approvals needed, agents and humans together.
    pub quorum: u8,
    /// Of those approvals, how many must come from humans.
    pub human_approvals: u8,
    /// Whether a passing test is needed.
    pub tests: bool,
    /// Whether the test must run in a container.
    pub container_required: bool,
}

impl Default for Settings {
    /// What a repository behaves like before anyone configures it: one human
    /// approval and no tests, as `required_approvals = 1` always meant.
    fn default() -> Self {
        Self {
            agent_reviewers: 0,
            quorum: 1,
            human_approvals: 1,
            tests: false,
            container_required: false,
        }
    }
}

impl From<magentos_contracts::VerificationSettings> for Settings {
    fn from(settings: magentos_contracts::VerificationSettings) -> Self {
        Self {
            agent_reviewers: settings.agent_reviewers,
            quorum: settings.quorum,
            human_approvals: settings.human_approvals,
            tests: settings.tests,
            container_required: settings.container_required,
        }
    }
}

impl From<Settings> for magentos_contracts::VerificationSettings {
    fn from(settings: Settings) -> Self {
        Self {
            agent_reviewers: settings.agent_reviewers,
            quorum: settings.quorum,
            human_approvals: settings.human_approvals,
            tests: settings.tests,
            container_required: settings.container_required,
        }
    }
}

impl Settings {
    /// Settings that keep every requirement of `self` and of `lower`: a lower
    /// scope adds requirements and never removes one it inherits.
    #[must_use]
    pub fn tighten(self, lower: Self) -> Self {
        Self {
            agent_reviewers: self.agent_reviewers.max(lower.agent_reviewers),
            quorum: self.quorum.max(lower.quorum),
            human_approvals: self.human_approvals.max(lower.human_approvals),
            tests: self.tests || lower.tests,
            container_required: self.container_required || lower.container_required,
        }
    }

    /// Whether the numbers can be satisfied at all.
    pub fn validate(self) -> Result<(), SettingsError> {
        if self.human_approvals > self.quorum {
            return Err(SettingsError::HumansExceedQuorum);
        }
        let agents_needed = self.quorum - self.human_approvals;
        if agents_needed > self.agent_reviewers {
            return Err(SettingsError::AgentsShort);
        }
        if self.container_required && !self.tests {
            return Err(SettingsError::ContainerWithoutTests);
        }
        Ok(())
    }
}

/// Why settings are refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SettingsError {
    /// More human approvals than the quorum.
    #[error("human approvals exceed the quorum")]
    HumansExceedQuorum,
    /// Not enough agent reviewers to reach the quorum with the humans asked.
    #[error("the quorum needs more agent reviewers than are asked for")]
    AgentsShort,
    /// A container is required for a test that is not.
    #[error("a container is required but tests are off")]
    ContainerWithoutTests,
}

/// What a verification task is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// Runs the checks.
    Test,
    /// Reads the change.
    Review,
}

/// A verification task to create.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskSpec {
    /// What it does.
    pub role: Role,
    /// Whether the change's author may not take it.
    pub exclude_author: bool,
    /// Whether a runner host that offers Docker is preferred.
    pub prefer_container: bool,
    /// Whether only a container will do, so the task waits otherwise.
    pub require_container: bool,
}

/// The verification tasks a change needs: one test when tests are on, then
/// one per agent reviewer.
pub fn plan(settings: Settings) -> Vec<TaskSpec> {
    let tests = settings.tests.then_some(TaskSpec {
        role: Role::Test,
        exclude_author: false,
        prefer_container: true,
        require_container: settings.container_required,
    });
    let reviews = (0..settings.agent_reviewers).map(|_| TaskSpec {
        role: Role::Review,
        exclude_author: true,
        prefer_container: false,
        require_container: false,
    });
    tests.into_iter().chain(reviews).collect()
}

impl Role {
    /// The role's name, as agents and tasks tag it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Review => "review",
        }
    }
}

/// The tag an agent carries to offer a role: it opts in by being given it,
/// and without it never takes a verification task.
pub fn role_offer_tag(role: Role) -> String {
    format!("io.magentos.agent.label.role.{}", role.as_str())
}

/// The tags a verification task carries, which the matching and the planner
/// read like any task's: the role the agent must offer, the container it must
/// or prefers to run in, and the author it must not be.
pub fn task_tags(spec: TaskSpec, author: &str) -> Vec<(String, String)> {
    let mut tags = vec![(
        format!(
            "io.magentos.task.requires.label.role.{}",
            spec.role.as_str()
        ),
        String::new(),
    )];
    if spec.require_container {
        tags.push((
            "io.magentos.task.requires.software.docker".to_owned(),
            String::new(),
        ));
    } else if spec.prefer_container {
        tags.push((
            "io.magentos.task.prefers.software.docker".to_owned(),
            String::new(),
        ));
    }
    if spec.exclude_author {
        tags.push((
            crate::eligibility::EXCLUDES_AGENT_TAG.to_owned(),
            author.to_owned(),
        ));
    }
    tags
}

/// One review of a change, in the order given (a later review of the same
/// reviewer replaces an earlier one).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Review {
    /// The reviewer's identity, unique across humans and agents.
    pub reviewer: String,
    /// Whether it is a human or an agent.
    pub kind: ReviewerKind,
    /// Whether the reviewer approves.
    pub approved: bool,
    /// The commit that was reviewed.
    pub commit_sha: String,
    /// What the reviewer found.
    pub findings: Vec<String>,
}

/// The state of one check of a test.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckStatus {
    /// Not finished.
    Running,
    /// Succeeded.
    Passed,
    /// Failed.
    Failed,
    /// Not run.
    Skipped,
}

/// One check of a test, such as `fmt`, `clippy`, or `test`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckOutcome {
    /// The check's name.
    pub name: String,
    /// How it ended.
    pub status: CheckStatus,
    /// The end of its output, kept as the finding when it fails.
    pub tail: String,
}

/// The result of a test: every check of a commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestResult {
    /// The commit that was tested.
    pub commit_sha: String,
    /// Where it ran.
    pub isolation: Isolation,
    /// Every check, run to the end whether or not an earlier one failed.
    pub checks: Vec<CheckOutcome>,
}

impl TestResult {
    fn status(&self) -> CheckStatus {
        if self.checks.iter().any(|c| c.status == CheckStatus::Failed) {
            CheckStatus::Failed
        } else if self.checks.is_empty()
            || self.checks.iter().any(|c| c.status == CheckStatus::Running)
        {
            CheckStatus::Running
        } else {
            CheckStatus::Passed
        }
    }
}

/// What the tests and reviews of a change amount to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// More is needed.
    Pending {
        /// What is missing, for people to read.
        missing: Vec<String>,
    },
    /// Every requirement is met.
    Passed,
    /// The change must be reworked.
    Failed {
        /// Why, from failed checks and from reviews.
        findings: Vec<String>,
    },
    /// It cannot pass as configured, whatever is done next.
    Blocked {
        /// Why.
        reason: String,
    },
}

/// Judges the tests and reviews of the change's current commit.
///
/// Reviews and tests of another commit, and reviews by the author, never
/// count. A reviewer's last review replaces its earlier ones.
pub fn judge(
    settings: Settings,
    author: Option<&str>,
    current_commit: &str,
    reviews: &[Review],
    tests: &[TestResult],
) -> Outcome {
    if let Err(error) = settings.validate() {
        return Outcome::Blocked {
            reason: error.to_string(),
        };
    }

    let mut latest: BTreeMap<&str, &Review> = BTreeMap::new();
    for review in reviews {
        if review.commit_sha == current_commit && Some(review.reviewer.as_str()) != author {
            latest.insert(review.reviewer.as_str(), review);
        }
    }
    let counted = count_approvals(author, current_commit, reviews);
    let approvals = counted.total() as usize;
    let human_approvals = counted.humans as usize;

    let mut findings = Vec::new();
    let mut missing = Vec::new();

    if settings.tests {
        let here: Vec<&TestResult> = tests
            .iter()
            .filter(|t| t.commit_sha == current_commit)
            .collect();
        let accepted: Vec<&TestResult> = here
            .iter()
            .copied()
            .filter(|t| !settings.container_required || t.isolation == Isolation::Container)
            .collect();
        match accepted.last().map(|t| (t.status(), *t)) {
            None if !here.is_empty() => {
                return Outcome::Blocked {
                    reason: "tests ran without a container, which is required".to_owned(),
                };
            }
            None => missing.push("a test".to_owned()),
            Some((CheckStatus::Failed, test)) => findings.extend(
                test.checks
                    .iter()
                    .filter(|c| c.status == CheckStatus::Failed)
                    .map(|c| format!("{} failed: {}", c.name, c.tail)),
            ),
            Some((CheckStatus::Running, _)) => missing.push("the test to finish".to_owned()),
            Some(_) => {}
        }
    }

    for review in latest.values().filter(|r| !r.approved) {
        findings.push(format!("{} asked for changes", review.reviewer));
        findings.extend(review.findings.iter().cloned());
    }

    if usize::from(settings.human_approvals) > human_approvals {
        missing.push(format!(
            "{} human approval(s)",
            usize::from(settings.human_approvals) - human_approvals
        ));
    }
    if usize::from(settings.quorum) > approvals {
        missing.push(format!(
            "{} approval(s)",
            usize::from(settings.quorum) - approvals
        ));
    }

    if !findings.is_empty() {
        return Outcome::Failed { findings };
    }
    if missing.is_empty() {
        return Outcome::Passed;
    }
    Outcome::Pending { missing }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "abc";

    fn review(who: &str, kind: ReviewerKind, approved: bool, sha: &str) -> Review {
        Review {
            reviewer: who.to_owned(),
            kind,
            approved,
            commit_sha: sha.to_owned(),
            findings: if approved {
                vec![]
            } else {
                vec![format!("{who} dislikes it")]
            },
        }
    }

    fn check(name: &str, status: CheckStatus) -> CheckOutcome {
        CheckOutcome {
            name: name.to_owned(),
            status,
            tail: format!("{name} output"),
        }
    }

    fn rust_test(isolation: Isolation, clippy: CheckStatus) -> TestResult {
        TestResult {
            commit_sha: SHA.to_owned(),
            isolation,
            checks: vec![
                check("fmt", CheckStatus::Passed),
                check("clippy", clippy),
                check("test", CheckStatus::Passed),
            ],
        }
    }

    fn consensus() -> Settings {
        Settings {
            agent_reviewers: 3,
            quorum: 2,
            human_approvals: 0,
            tests: true,
            container_required: false,
        }
    }

    #[test]
    fn default_settings_keep_one_human_approval() {
        let settings = Settings::default();
        assert!(plan(settings).is_empty());
        assert_eq!(
            judge(
                settings,
                None,
                SHA,
                &[review("ann", ReviewerKind::Human, true, SHA)],
                &[]
            ),
            Outcome::Passed
        );
        assert!(matches!(
            judge(settings, None, SHA, &[], &[]),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn a_review_task_asks_for_its_role_and_not_the_author() {
        let spec = plan(consensus())[1];
        let tags = task_tags(spec, "author");
        assert!(tags.contains(&(
            "io.magentos.task.requires.label.role.review".to_owned(),
            String::new()
        )));
        assert!(tags.contains(&(
            crate::eligibility::EXCLUDES_AGENT_TAG.to_owned(),
            "author".to_owned()
        )));
        assert_eq!(
            role_offer_tag(Role::Review),
            "io.magentos.agent.label.role.review"
        );
    }

    #[test]
    fn a_test_prefers_docker_unless_it_requires_it() {
        let preferred = task_tags(plan(consensus())[0], "author");
        assert!(
            preferred
                .iter()
                .any(|(k, _)| k.contains("prefers.software.docker"))
        );
        let required = task_tags(
            plan(Settings {
                container_required: true,
                ..consensus()
            })[0],
            "a",
        );
        assert!(
            required
                .iter()
                .any(|(k, _)| k.contains("requires.software.docker"))
        );
        assert!(!required.iter().any(|(k, _)| k.contains("prefers")));
    }

    #[test]
    fn plan_asks_for_one_test_and_each_reviewer() {
        let specs = plan(Settings {
            container_required: true,
            ..consensus()
        });
        assert_eq!(specs.len(), 4);
        assert_eq!(specs[0].role, Role::Test);
        assert!(specs[0].prefer_container && specs[0].require_container);
        assert!(
            specs[1..]
                .iter()
                .all(|s| s.role == Role::Review && s.exclude_author)
        );
    }

    #[test]
    fn two_of_three_and_a_passing_test_pass() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        let tests = [rust_test(Isolation::Container, CheckStatus::Passed)];
        assert_eq!(
            judge(consensus(), Some("author"), SHA, &reviews, &tests),
            Outcome::Passed
        );
    }

    #[test]
    fn a_failed_check_fails_with_its_tail() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        let tests = [rust_test(Isolation::Worktree, CheckStatus::Failed)];
        let Outcome::Failed { findings } = judge(consensus(), None, SHA, &reviews, &tests) else {
            panic!("expected a failure");
        };
        assert_eq!(findings, ["clippy failed: clippy output"]);
    }

    #[test]
    fn a_running_or_missing_test_is_pending() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        assert!(matches!(
            judge(consensus(), None, SHA, &reviews, &[]),
            Outcome::Pending { .. }
        ));
        let mut running = rust_test(Isolation::Worktree, CheckStatus::Running);
        running.checks[2].status = CheckStatus::Running;
        assert!(matches!(
            judge(consensus(), None, SHA, &reviews, &[running]),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn work_on_another_commit_does_not_count() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, "old"),
            review("a2", ReviewerKind::Agent, true, "old"),
        ];
        let mut stale = rust_test(Isolation::Container, CheckStatus::Passed);
        stale.commit_sha = "old".to_owned();
        assert!(matches!(
            judge(consensus(), None, SHA, &reviews, &[stale]),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn the_author_cannot_review_their_own_change() {
        let reviews = [
            review("author", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        let tests = [rust_test(Isolation::Container, CheckStatus::Passed)];
        assert!(matches!(
            judge(consensus(), Some("author"), SHA, &reviews, &tests),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn a_reviewer_counts_once_and_the_last_review_wins() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, false, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        let tests = [rust_test(Isolation::Container, CheckStatus::Passed)];
        assert_eq!(
            judge(consensus(), None, SHA, &reviews, &tests),
            Outcome::Passed
        );
    }

    #[test]
    fn a_rejection_sends_the_change_back_with_findings() {
        let reviews = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, false, SHA),
        ];
        let tests = [rust_test(Isolation::Container, CheckStatus::Passed)];
        let Outcome::Failed { findings } = judge(consensus(), None, SHA, &reviews, &tests) else {
            panic!("expected a failure");
        };
        assert!(findings.iter().any(|f| f.contains("a2 dislikes it")));
    }

    #[test]
    fn a_required_container_is_not_replaced_by_a_worktree() {
        let settings = Settings {
            container_required: true,
            ..consensus()
        };
        let tests = [rust_test(Isolation::Worktree, CheckStatus::Passed)];
        assert!(matches!(
            judge(settings, None, SHA, &[], &tests),
            Outcome::Blocked { .. }
        ));
        assert!(matches!(
            judge(settings, None, SHA, &[], &[]),
            Outcome::Pending { .. }
        ));
    }

    #[test]
    fn agents_alone_can_merge_but_a_human_quota_is_kept() {
        let settings = Settings {
            human_approvals: 1,
            ..consensus()
        };
        let agents = [
            review("a1", ReviewerKind::Agent, true, SHA),
            review("a2", ReviewerKind::Agent, true, SHA),
        ];
        let tests = [rust_test(Isolation::Container, CheckStatus::Passed)];
        assert!(matches!(
            judge(settings, None, SHA, &agents, &tests),
            Outcome::Pending { .. }
        ));
        let with_human = [
            agents[0].clone(),
            review("ann", ReviewerKind::Human, true, SHA),
        ];
        assert_eq!(
            judge(settings, None, SHA, &with_human, &tests),
            Outcome::Passed
        );
    }

    #[test]
    fn unsatisfiable_settings_block() {
        let settings = Settings {
            agent_reviewers: 1,
            quorum: 3,
            human_approvals: 0,
            ..consensus()
        };
        assert_eq!(settings.validate(), Err(SettingsError::AgentsShort));
        assert!(matches!(
            judge(settings, None, SHA, &[], &[]),
            Outcome::Blocked { .. }
        ));
    }

    #[test]
    fn tightening_never_relaxes() {
        let org = Settings {
            tests: true,
            quorum: 2,
            agent_reviewers: 2,
            ..Settings::default()
        };
        let repo = Settings {
            tests: false,
            quorum: 1,
            ..Settings::default()
        };
        let effective = org.tighten(repo);
        assert!(effective.tests);
        assert_eq!(effective.quorum, 2);
        assert_eq!(effective.agent_reviewers, 2);
    }

    #[test]
    fn counts_approvals_by_kind_skipping_the_author_and_old_commits() {
        let review = |who: &str, kind, approved, commit: &str| Review {
            reviewer: who.into(),
            kind,
            approved,
            commit_sha: commit.into(),
            findings: vec![],
        };
        let reviews = [
            review("op", ReviewerKind::Human, true, "c1"),
            review("bot", ReviewerKind::Agent, true, "c1"),
            review("bot", ReviewerKind::Agent, false, "c1"),
            review("old", ReviewerKind::Agent, true, "c0"),
            review("author", ReviewerKind::Agent, true, "c1"),
        ];
        // The bot's last review asked for changes, so it no longer counts.
        assert_eq!(
            count_approvals(Some("author"), "c1", &reviews),
            ApprovalCount {
                humans: 1,
                agents: 0
            }
        );
    }
}
