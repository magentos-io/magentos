//! The provider-neutral tracker interface and its registry.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use magentos_contracts::{
    NewTrackerIssue, TrackerContainer, TrackerIssue, TrackerPage, TrackerPageRequest, TrackerState,
};
use magentos_domain::BaseUrlPolicy;

use crate::{GithubAdapter, ProviderError, TrackerContext, TrackerHttp};

/// Reads repositories and issues from one kind of external tracker, and opens
/// issues in those that support it.
///
/// Implementations translate between the provider's API and the normalized
/// contracts. They hold no credentials: each call receives the connection's
/// [`TrackerContext`].
#[async_trait]
pub trait TrackerAdapter: Send + Sync {
    /// Registry key, the same value as the connection's provider kind.
    fn kind(&self) -> &str;

    /// Lists the repositories or projects the connection can reach.
    async fn discover(
        &self,
        context: &TrackerContext,
        page: &TrackerPageRequest,
    ) -> Result<TrackerPage<TrackerContainer>, ProviderError>;

    /// Lists issues in `target`, optionally restricted to one normalized state.
    async fn list_issues(
        &self,
        context: &TrackerContext,
        target: &str,
        state: Option<TrackerState>,
        page: &TrackerPageRequest,
    ) -> Result<TrackerPage<TrackerIssue>, ProviderError>;

    /// Reads one issue by its canonical `external_id`.
    async fn get_issue(
        &self,
        context: &TrackerContext,
        external_id: &str,
    ) -> Result<TrackerIssue, ProviderError>;

    /// Opens `issue` in `target` and returns it as the tracker now shows it.
    /// Trackers that cannot open issues refuse with
    /// [`ProviderError::Unsupported`].
    async fn create_issue(
        &self,
        _context: &TrackerContext,
        _target: &str,
        _issue: &NewTrackerIssue,
    ) -> Result<TrackerIssue, ProviderError> {
        Err(ProviderError::Unsupported(format!(
            "provider {} cannot open issues",
            self.kind()
        )))
    }
}

/// Tracker adapters indexed by provider kind.
#[derive(Clone, Default)]
pub struct TrackerRegistry {
    adapters: HashMap<String, Arc<dyn TrackerAdapter>>,
}

impl TrackerRegistry {
    /// Registers the built-in tracker adapters over one hardened transport.
    pub fn with_builtin(policy: BaseUrlPolicy) -> Self {
        let http = TrackerHttp::new(policy);
        let mut registry = Self::default();
        registry.register(GithubAdapter::new(http));
        registry
    }

    /// Registers or replaces the adapter for its provider kind.
    pub fn register(&mut self, adapter: impl TrackerAdapter + 'static) {
        self.adapters
            .insert(adapter.kind().to_owned(), Arc::new(adapter));
    }

    /// Resolves the adapter for a provider kind.
    pub fn get(&self, provider: &str) -> Result<Arc<dyn TrackerAdapter>, ProviderError> {
        self.adapters.get(provider).cloned().ok_or_else(|| {
            ProviderError::Unsupported(format!(
                "provider {provider} does not support issue operations"
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use magentos_domain::BaseUrlPolicy;

    use super::TrackerRegistry;
    use crate::ProviderError;

    #[test]
    fn builtin_registry_serves_github_only_for_now() {
        let registry = TrackerRegistry::with_builtin(BaseUrlPolicy::default());

        assert!(registry.get("github").is_ok());
        for provider in ["gitlab", "jira", "generic_git", "unknown"] {
            assert!(
                matches!(registry.get(provider), Err(ProviderError::Unsupported(_))),
                "{provider}"
            );
        }
    }
}
