//! External places an environment can be mirrored to or from, such as the
//! variables and secrets of a GitHub repository or one of its environments.
//!
//! A target never returns a secret's value: GitHub, like most platforms,
//! lists names only. So a pull brings variables and secret *names*, and a push
//! writes both. Like the other adapters this one holds no credentials of its
//! own and must never run while a database transaction is open.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;

use magentos_domain::BaseUrlPolicy;

use crate::{GithubAdapter, ProviderError, TrackerContext, TrackerHttp};

/// Where on the platform an environment is mirrored.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteTarget {
    /// The repository in the platform's terms, such as `acme/app`.
    pub repository: String,
    /// A named environment of the repository; the repository's own variables
    /// and secrets when absent.
    pub environment: Option<String>,
}

/// A variable as the platform holds it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteVariable {
    /// Its name.
    pub name: String,
    /// Its value.
    pub value: String,
}

/// What the platform holds for a target.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RemoteState {
    /// Its variables, with values, by name.
    pub variables: Vec<RemoteVariable>,
    /// The names of its secrets, which the platform never discloses.
    pub secrets: Vec<String>,
}

/// An external platform that holds environments.
#[async_trait]
pub trait EnvironmentTargetAdapter: Send + Sync {
    /// Registry key, the same value as the connection's provider kind.
    fn kind(&self) -> &str;

    /// Reads the target's variables and the names of its secrets.
    async fn read(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
    ) -> Result<RemoteState, ProviderError>;

    /// Creates the variable, or changes its value.
    async fn put_variable(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError>;

    /// Deletes a variable; deleting one that is gone is not an error.
    async fn delete_variable(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError>;

    /// Creates the secret, or replaces its value.
    async fn put_secret(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError>;

    /// Deletes a secret; deleting one that is gone is not an error.
    async fn delete_secret(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError>;
}

/// Environment target adapters indexed by provider kind.
#[derive(Clone, Default)]
pub struct EnvironmentTargetRegistry {
    adapters: HashMap<String, Arc<dyn EnvironmentTargetAdapter>>,
}

impl EnvironmentTargetRegistry {
    /// Registers the built-in adapters over one hardened transport.
    pub fn with_builtin(policy: BaseUrlPolicy) -> Self {
        let http = TrackerHttp::new(policy);
        let mut registry = Self::default();
        registry.register(GithubAdapter::new(http));
        registry
    }

    /// Registers or replaces the adapter for its provider kind.
    pub fn register(&mut self, adapter: impl EnvironmentTargetAdapter + 'static) {
        self.adapters
            .insert(adapter.kind().to_owned(), Arc::new(adapter));
    }

    /// Resolves the adapter for a provider kind.
    pub fn get(&self, provider: &str) -> Result<Arc<dyn EnvironmentTargetAdapter>, ProviderError> {
        self.adapters.get(provider).cloned().ok_or_else(|| {
            ProviderError::Unsupported(format!("provider {provider} does not hold environments"))
        })
    }
}

/// A platform that keeps its variables and secrets in memory, for tests.
#[cfg(feature = "testing")]
#[derive(Clone, Default)]
pub struct InMemoryEnvironmentTarget {
    state: Arc<std::sync::Mutex<MemoryState>>,
}

#[cfg(feature = "testing")]
#[derive(Default)]
struct MemoryState {
    variables: std::collections::BTreeMap<String, String>,
    secrets: std::collections::BTreeMap<String, String>,
    /// Names whose writes fail, to test a run that goes on past a failure.
    refuse: std::collections::BTreeSet<String>,
}

#[cfg(feature = "testing")]
impl InMemoryEnvironmentTarget {
    /// Seeds a variable the platform already holds.
    pub fn with_variable(self, name: &str, value: &str) -> Self {
        self.state
            .lock()
            .unwrap()
            .variables
            .insert(name.to_owned(), value.to_owned());
        self
    }

    /// Seeds a secret the platform already holds.
    pub fn with_secret(self, name: &str, value: &str) -> Self {
        self.state
            .lock()
            .unwrap()
            .secrets
            .insert(name.to_owned(), value.to_owned());
        self
    }

    /// Makes writes to `name` fail.
    pub fn refusing(self, name: &str) -> Self {
        self.state.lock().unwrap().refuse.insert(name.to_owned());
        self
    }

    /// The variable's value on the platform.
    pub fn variable(&self, name: &str) -> Option<String> {
        self.state.lock().unwrap().variables.get(name).cloned()
    }

    /// The secret's value on the platform, which a real one never discloses.
    pub fn secret(&self, name: &str) -> Option<String> {
        self.state.lock().unwrap().secrets.get(name).cloned()
    }

    fn check(&self, name: &str) -> Result<(), ProviderError> {
        if self.state.lock().unwrap().refuse.contains(name) {
            return Err(ProviderError::Upstream(format!("{name} is refused")));
        }
        Ok(())
    }
}

#[cfg(feature = "testing")]
#[async_trait]
impl EnvironmentTargetAdapter for InMemoryEnvironmentTarget {
    fn kind(&self) -> &str {
        "github"
    }

    async fn read(
        &self,
        _context: &TrackerContext,
        _target: &RemoteTarget,
    ) -> Result<RemoteState, ProviderError> {
        let state = self.state.lock().unwrap();
        Ok(RemoteState {
            variables: state
                .variables
                .iter()
                .map(|(name, value)| RemoteVariable {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
            secrets: state.secrets.keys().cloned().collect(),
        })
    }

    async fn put_variable(
        &self,
        _context: &TrackerContext,
        _target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError> {
        self.check(name)?;
        self.state
            .lock()
            .unwrap()
            .variables
            .insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    async fn delete_variable(
        &self,
        _context: &TrackerContext,
        _target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError> {
        self.state.lock().unwrap().variables.remove(name);
        Ok(())
    }

    async fn put_secret(
        &self,
        _context: &TrackerContext,
        _target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError> {
        self.check(name)?;
        self.state
            .lock()
            .unwrap()
            .secrets
            .insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    async fn delete_secret(
        &self,
        _context: &TrackerContext,
        _target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError> {
        self.state.lock().unwrap().secrets.remove(name);
        Ok(())
    }
}
