//! Domain state machines and invariants independent of transports and storage.

use std::{collections::HashMap, sync::Arc};

use magentos_contracts::{ConnectionAuthMethod, ConnectionProvider};
use serde_json::Value;
use thiserror::Error;

pub mod access;
pub mod authorization;
mod base_url;
pub mod blueprints;
pub mod brief;
pub mod catalog;
mod change_delta;
mod change_status;
mod eligibility;
pub mod environment;
pub mod flow;
pub mod guardrails;
pub mod image;
pub mod instructions;
pub mod inventory;
pub mod limits;
pub mod loop_def;
pub mod matching;
pub mod matrix;
pub mod placement;
pub mod planner;
pub mod preferences;
mod push;
mod retry;
pub mod run_profile;
pub mod skills;
pub mod sync;
pub mod verification;
pub mod versioning;

pub use base_url::{BaseUrlPolicy, host_is_public, ip_is_public, validate_base_url};
pub use change_delta::field_delta;
pub use change_status::ChangeStatus;
pub use eligibility::{EXCLUDES_AGENT_TAG, HostFacts, Offer, requirements_met, reservation};
pub use push::{PushRefusal, RefUpdate, check_scope, evaluate_push, push_target, task_ref};
pub use retry::{RetryDecision, RetryPolicy};

/// Lifecycle state of a logical unit of development work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskStatus {
    /// Dependencies are satisfied and the task can be claimed.
    Ready,
    /// An agent currently holds a task lease.
    Claimed,
    /// An assigned run is executing.
    Running,
    /// An explicit dependency or resource prevents progress.
    Blocked,
    /// A result was published and awaits integration or review.
    ChangeProposed,
    /// Completion policy has been satisfied.
    Completed,
    /// Retry policy is exhausted or the task reached a terminal failure.
    Failed,
    /// The task was withdrawn before completion.
    Cancelled,
}

impl TaskStatus {
    /// Returns the stable persisted representation of this state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Claimed => "claimed",
            Self::Running => "running",
            Self::Blocked => "blocked",
            Self::ChangeProposed => "change_proposed",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses a persisted task status while rejecting unknown values.
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "ready" => Ok(Self::Ready),
            "claimed" => Ok(Self::Claimed),
            "running" => Ok(Self::Running),
            "blocked" => Ok(Self::Blocked),
            "change_proposed" => Ok(Self::ChangeProposed),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(DomainError::UnknownTaskStatus(value.to_owned())),
        }
    }

    /// Returns whether a task can receive a new lease.
    ///
    /// A claimed task can be claimed again only after storage verifies that its
    /// existing lease has expired or belongs to the idempotent caller.
    pub fn can_claim(self) -> bool {
        matches!(self, Self::Ready | Self::Claimed)
    }

    /// Returns every status for which [`TaskStatus::can_claim`] holds, for
    /// queries that look for claimable tasks.
    pub fn claimable() -> &'static [Self] {
        &[Self::Ready, Self::Claimed]
    }

    /// Returns whether the holder of a lease can extend it.
    ///
    /// Storage additionally verifies holder, fencing epoch, and expiry.
    pub fn can_renew(self) -> bool {
        matches!(self, Self::Claimed | Self::Running)
    }

    /// Returns every status for which [`TaskStatus::can_renew`] holds: those in
    /// which a lease is held, and an attempt ends if it lapses.
    pub fn held() -> &'static [Self] {
        &[Self::Claimed, Self::Running]
    }

    /// Returns whether the holder of a lease can give the task back.
    ///
    /// Releasing returns the task to [`TaskStatus::Ready`].
    pub fn can_release(self) -> bool {
        matches!(self, Self::Claimed | Self::Running)
    }

    /// Returns whether the holder of a lease can publish a change for the task.
    ///
    /// Proposing moves the task to [`TaskStatus::ChangeProposed`]. Storage
    /// additionally verifies holder, fencing epoch, and expiry.
    pub fn can_propose(self) -> bool {
        matches!(self, Self::Claimed | Self::Running)
    }

    /// Returns whether the operator may send the task back to the queue:
    /// only a task that stopped, failed or blocked, needs that.
    pub fn can_requeue(self) -> bool {
        matches!(self, Self::Failed | Self::Blocked)
    }

    /// Returns where a task with a proposed change goes once that change
    /// ends: [`TaskStatus::Completed`] when it was integrated, otherwise back
    /// to [`TaskStatus::Ready`] while attempts remain, or
    /// [`TaskStatus::Failed`].
    ///
    /// `None` when the task is no longer waiting on its change, such as one
    /// an operator cancelled meanwhile: its state was decided elsewhere.
    pub fn after_change(self, integrated: bool, attempts: u32, max_attempts: u32) -> Option<Self> {
        if self != Self::ChangeProposed {
            return None;
        }
        Some(if integrated {
            Self::Completed
        } else if attempts < max_attempts {
            Self::Ready
        } else {
            Self::Failed
        })
    }
}

#[derive(Debug, Error)]
pub enum DomainError {
    /// A database value does not map to a supported task lifecycle state.
    #[error("unknown task status: {0}")]
    UnknownTaskStatus(String),
    /// A database value does not map to a supported change lifecycle state.
    #[error("unknown change status: {0}")]
    UnknownChangeStatus(String),
    /// A change was asked to skip or reverse its lifecycle.
    #[error("a change cannot move from {from} to {to}")]
    InvalidChangeTransition {
        /// State the change is in.
        from: ChangeStatus,
        /// State that was requested.
        to: ChangeStatus,
    },
}

/// Validates connection configuration for one external provider integration.
pub trait ConnectionProviderAdapter: Send + Sync {
    /// Registry key used to resolve this adapter.
    fn kind(&self) -> &str;

    /// Validates the credential method and non-secret provider configuration.
    fn validate_connection(
        &self,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError>;
}

/// Registry for built-in and future provider adapters.
#[derive(Clone, Default)]
pub struct ConnectionProviderRegistry {
    adapters: HashMap<String, Arc<dyn ConnectionProviderAdapter>>,
}

impl ConnectionProviderRegistry {
    /// Registers the built-in GitHub, GitLab, Jira, and generic-Git adapters
    /// with the strict [`BaseUrlPolicy`].
    pub fn with_builtin() -> Self {
        Self::with_builtin_policy(BaseUrlPolicy::default())
    }

    /// Registers the built-in adapters with an explicit `base_url` policy.
    pub fn with_builtin_policy(policy: BaseUrlPolicy) -> Self {
        let mut registry = Self::default();
        registry
            .register(GithubAdapter { policy })
            .expect("builtin provider kinds must be unique");
        registry
            .register(GitlabAdapter { policy })
            .expect("builtin provider kinds must be unique");
        registry
            .register(JiraAdapter { policy })
            .expect("builtin provider kinds must be unique");
        registry
            .register(GenericGitAdapter)
            .expect("builtin provider kinds must be unique");
        registry
    }

    /// Registers an adapter for a provider kind.
    pub fn register(
        &mut self,
        adapter: impl ConnectionProviderAdapter + 'static,
    ) -> Result<(), ConnectionProviderError> {
        let kind = adapter.kind().to_owned();
        ConnectionProvider::new(&kind).map_err(|_| ConnectionProviderError::InvalidProviderKind)?;
        if self
            .adapters
            .insert(kind.clone(), Arc::new(adapter))
            .is_some()
        {
            return Err(ConnectionProviderError::DuplicateProvider(kind));
        }
        Ok(())
    }

    /// Validates a connection through its registered provider adapter.
    pub fn validate_connection(
        &self,
        provider: &ConnectionProvider,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError> {
        let adapter = self.adapters.get(provider.as_str()).ok_or_else(|| {
            ConnectionProviderError::ProviderUnavailable(provider.as_str().to_owned())
        })?;
        adapter.validate_connection(auth_method, provider_config)
    }
}

/// Errors raised by the connection provider registry and its adapters.
#[derive(Debug, Error)]
pub enum ConnectionProviderError {
    /// The provider key cannot be registered.
    #[error("provider kind is invalid")]
    InvalidProviderKind,
    /// Multiple adapters attempted to register the same provider key.
    #[error("provider adapter already registered: {0}")]
    DuplicateProvider(String),
    /// No adapter has been registered for the requested provider.
    #[error("provider adapter is unavailable: {0}")]
    ProviderUnavailable(String),
    /// The provider does not support the requested credential method.
    #[error("provider does not support the requested authentication method")]
    UnsupportedAuthenticationMethod,
    /// The provider received non-object configuration.
    #[error("provider configuration must be a JSON object")]
    InvalidConfiguration,
    /// The configured `base_url` is malformed or names a disallowed host.
    #[error("provider base_url {0}")]
    InvalidBaseUrl(&'static str),
    /// A setting the provider requires is absent or malformed.
    #[error("provider configuration requires {0}")]
    MissingSetting(&'static str),
}

struct GithubAdapter {
    policy: BaseUrlPolicy,
}

impl ConnectionProviderAdapter for GithubAdapter {
    fn kind(&self) -> &str {
        "github"
    }

    fn validate_connection(
        &self,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError> {
        validate_provider_configuration(
            auth_method,
            provider_config,
            &[
                ConnectionAuthMethod::OAuth,
                ConnectionAuthMethod::PersonalAccessToken,
            ],
        )?;
        validate_optional_base_url(provider_config, self.policy)
    }
}

struct GitlabAdapter {
    policy: BaseUrlPolicy,
}

impl ConnectionProviderAdapter for GitlabAdapter {
    fn kind(&self) -> &str {
        "gitlab"
    }

    fn validate_connection(
        &self,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError> {
        validate_provider_configuration(
            auth_method,
            provider_config,
            &[
                ConnectionAuthMethod::OAuth,
                ConnectionAuthMethod::PersonalAccessToken,
            ],
        )?;
        validate_optional_base_url(provider_config, self.policy)
    }
}

/// Jira Cloud authenticated with an account email and an API token.
///
/// `provider_config` must carry the site `base_url` and the account `email`;
/// the API token is the connection credential. OAuth is not supported yet.
struct JiraAdapter {
    policy: BaseUrlPolicy,
}

impl ConnectionProviderAdapter for JiraAdapter {
    fn kind(&self) -> &str {
        "jira"
    }

    fn validate_connection(
        &self,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError> {
        validate_provider_configuration(
            auth_method,
            provider_config,
            &[ConnectionAuthMethod::PersonalAccessToken],
        )?;
        if provider_config.get("base_url").is_none() {
            return Err(ConnectionProviderError::MissingSetting("base_url"));
        }
        validate_optional_base_url(provider_config, self.policy)?;
        let email = provider_config
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .ok_or(ConnectionProviderError::MissingSetting("email"))?;
        if !email.contains('@') {
            return Err(ConnectionProviderError::MissingSetting("a valid email"));
        }
        Ok(())
    }
}

/// Validates `base_url` when the configuration supplies one.
fn validate_optional_base_url(
    provider_config: &Value,
    policy: BaseUrlPolicy,
) -> Result<(), ConnectionProviderError> {
    match provider_config.get("base_url") {
        None => Ok(()),
        Some(Value::String(value)) => validate_base_url(value, policy).map(|_| ()),
        Some(_) => Err(ConnectionProviderError::InvalidBaseUrl("must be a string")),
    }
}

struct GenericGitAdapter;

impl ConnectionProviderAdapter for GenericGitAdapter {
    fn kind(&self) -> &str {
        "generic_git"
    }

    fn validate_connection(
        &self,
        auth_method: ConnectionAuthMethod,
        provider_config: &Value,
    ) -> Result<(), ConnectionProviderError> {
        validate_provider_configuration(
            auth_method,
            provider_config,
            &[
                ConnectionAuthMethod::Public,
                ConnectionAuthMethod::HttpsToken,
                ConnectionAuthMethod::SshKey,
            ],
        )
    }
}

fn validate_provider_configuration(
    auth_method: ConnectionAuthMethod,
    provider_config: &Value,
    supported_methods: &[ConnectionAuthMethod],
) -> Result<(), ConnectionProviderError> {
    if !supported_methods.contains(&auth_method) {
        return Err(ConnectionProviderError::UnsupportedAuthenticationMethod);
    }
    if !provider_config.is_object() {
        return Err(ConnectionProviderError::InvalidConfiguration);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ConnectionAuthMethod, ConnectionProvider};
    use serde_json::json;

    use super::{
        ConnectionProviderAdapter, ConnectionProviderError, ConnectionProviderRegistry, TaskStatus,
    };

    #[test]
    fn only_a_stopped_task_can_be_requeued() {
        for status in [TaskStatus::Failed, TaskStatus::Blocked] {
            assert!(status.can_requeue(), "{status:?}");
        }
        for status in [
            TaskStatus::Ready,
            TaskStatus::Claimed,
            TaskStatus::Running,
            TaskStatus::ChangeProposed,
            TaskStatus::Completed,
            TaskStatus::Cancelled,
        ] {
            assert!(!status.can_requeue(), "{status:?}");
        }
    }

    #[test]
    fn a_task_completes_with_its_change_or_retries_while_attempts_remain() {
        let waiting = TaskStatus::ChangeProposed;
        assert_eq!(
            waiting.after_change(true, 3, 3),
            Some(TaskStatus::Completed)
        );
        assert_eq!(waiting.after_change(false, 1, 3), Some(TaskStatus::Ready));
        assert_eq!(waiting.after_change(false, 3, 3), Some(TaskStatus::Failed));
        assert_eq!(TaskStatus::Cancelled.after_change(true, 1, 3), None);
    }

    #[test]
    fn only_ready_or_claimed_tasks_can_be_claimed() {
        assert!(TaskStatus::Ready.can_claim());
        assert!(TaskStatus::Claimed.can_claim());
        assert!(!TaskStatus::Completed.can_claim());
    }

    #[test]
    fn claimable_lists_exactly_the_statuses_that_can_be_claimed() {
        for status in [
            TaskStatus::Ready,
            TaskStatus::Claimed,
            TaskStatus::Running,
            TaskStatus::Blocked,
            TaskStatus::ChangeProposed,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert_eq!(
                TaskStatus::claimable().contains(&status),
                status.can_claim(),
                "{status:?}"
            );
            assert_eq!(
                TaskStatus::held().contains(&status),
                status.can_renew(),
                "{status:?}"
            );
        }
    }

    #[test]
    fn only_leased_tasks_can_be_renewed_or_released() {
        for status in [TaskStatus::Claimed, TaskStatus::Running] {
            assert!(status.can_renew());
            assert!(status.can_release());
        }
        for status in [
            TaskStatus::Ready,
            TaskStatus::Blocked,
            TaskStatus::ChangeProposed,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert!(!status.can_renew());
            assert!(!status.can_release());
        }
    }

    #[test]
    fn only_leased_tasks_can_propose_a_change() {
        for status in [TaskStatus::Claimed, TaskStatus::Running] {
            assert!(status.can_propose());
        }
        for status in [
            TaskStatus::Ready,
            TaskStatus::Blocked,
            TaskStatus::ChangeProposed,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert!(!status.can_propose());
        }
    }

    #[test]
    fn every_status_round_trips_through_its_persisted_form() {
        for status in [
            TaskStatus::Ready,
            TaskStatus::Claimed,
            TaskStatus::Running,
            TaskStatus::Blocked,
            TaskStatus::ChangeProposed,
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert_eq!(TaskStatus::parse(status.as_str()).unwrap(), status);
        }
        assert!(TaskStatus::parse("unknown").is_err());
    }

    #[test]
    fn cancelled_tasks_cannot_be_claimed() {
        assert!(!TaskStatus::Cancelled.can_claim());
    }

    #[test]
    fn builtins_validate_only_supported_authentication_methods() {
        let registry = ConnectionProviderRegistry::with_builtin();
        let github = ConnectionProvider::new("github").expect("builtin provider kind");
        assert!(
            registry
                .validate_connection(
                    &github,
                    ConnectionAuthMethod::PersonalAccessToken,
                    &json!({}),
                )
                .is_ok()
        );
        assert!(matches!(
            registry.validate_connection(&github, ConnectionAuthMethod::SshKey, &json!({})),
            Err(ConnectionProviderError::UnsupportedAuthenticationMethod)
        ));
    }

    fn validate(
        provider: &str,
        auth_method: ConnectionAuthMethod,
        config: serde_json::Value,
    ) -> Result<(), ConnectionProviderError> {
        ConnectionProviderRegistry::with_builtin().validate_connection(
            &ConnectionProvider::new(provider).expect("provider kind"),
            auth_method,
            &config,
        )
    }

    #[test]
    fn jira_needs_an_api_token_a_site_url_and_an_email() {
        let pat = ConnectionAuthMethod::PersonalAccessToken;
        let config = json!({"base_url": "https://acme.atlassian.net", "email": "dev@acme.test"});
        assert!(validate("jira", pat, config).is_ok());

        assert!(matches!(
            validate(
                "jira",
                ConnectionAuthMethod::OAuth,
                json!({"base_url": "https://acme.atlassian.net", "email": "dev@acme.test"}),
            ),
            Err(ConnectionProviderError::UnsupportedAuthenticationMethod)
        ));
        assert!(matches!(
            validate("jira", pat, json!({"email": "dev@acme.test"})),
            Err(ConnectionProviderError::MissingSetting("base_url"))
        ));
        assert!(matches!(
            validate(
                "jira",
                pat,
                json!({"base_url": "https://acme.atlassian.net"})
            ),
            Err(ConnectionProviderError::MissingSetting("email"))
        ));
        assert!(matches!(
            validate(
                "jira",
                pat,
                json!({"base_url": "https://acme.atlassian.net", "email": "not-an-email"}),
            ),
            Err(ConnectionProviderError::MissingSetting(_))
        ));
    }

    #[test]
    fn jira_rejects_unsafe_site_urls() {
        let pat = ConnectionAuthMethod::PersonalAccessToken;
        for base_url in [
            "http://acme.atlassian.net",
            "https://169.254.169.254",
            "https://localhost",
        ] {
            assert!(
                matches!(
                    validate(
                        "jira",
                        pat,
                        json!({"base_url": base_url, "email": "dev@acme.test"})
                    ),
                    Err(ConnectionProviderError::InvalidBaseUrl(_))
                ),
                "{base_url}"
            );
        }
    }

    #[test]
    fn github_and_gitlab_validate_an_optional_base_url() {
        let pat = ConnectionAuthMethod::PersonalAccessToken;
        for provider in ["github", "gitlab"] {
            assert!(validate(provider, pat, json!({})).is_ok());
            assert!(
                validate(
                    provider,
                    pat,
                    json!({"base_url": "https://git.example.com"})
                )
                .is_ok()
            );
            assert!(matches!(
                validate(provider, pat, json!({"base_url": "http://git.example.com"})),
                Err(ConnectionProviderError::InvalidBaseUrl(_))
            ));
            assert!(matches!(
                validate(provider, pat, json!({"base_url": 7})),
                Err(ConnectionProviderError::InvalidBaseUrl(_))
            ));
        }
    }

    #[test]
    fn the_development_policy_lets_adapters_target_local_trackers() {
        let registry = ConnectionProviderRegistry::with_builtin_policy(super::BaseUrlPolicy {
            allow_private_hosts: true,
        });
        let github = ConnectionProvider::new("github").expect("provider kind");
        assert!(
            registry
                .validate_connection(
                    &github,
                    ConnectionAuthMethod::PersonalAccessToken,
                    &json!({"base_url": "http://127.0.0.1:9999"}),
                )
                .is_ok()
        );
    }

    #[test]
    fn registry_accepts_future_provider_adapters() {
        struct TestAdapter;

        impl ConnectionProviderAdapter for TestAdapter {
            fn kind(&self) -> &str {
                "test_provider"
            }

            fn validate_connection(
                &self,
                _auth_method: ConnectionAuthMethod,
                _provider_config: &serde_json::Value,
            ) -> Result<(), ConnectionProviderError> {
                Ok(())
            }
        }

        let mut registry = ConnectionProviderRegistry::with_builtin();
        registry
            .register(TestAdapter)
            .expect("adapter must register");
        let provider = ConnectionProvider::new("test_provider").expect("provider kind");
        assert!(
            registry
                .validate_connection(&provider, ConnectionAuthMethod::OAuth, &json!({}))
                .is_ok()
        );
    }
}
