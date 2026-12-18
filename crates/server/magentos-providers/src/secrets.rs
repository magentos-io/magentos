//! The vault that keeps the values of scoped secrets.
//!
//! The control plane's database knows which secrets exist; the values live
//! only here, one entry per scope and name, at
//! `{organizations|users|projects}/<uuid>/<NAME>`.

use async_trait::async_trait;
use magentos_contracts::{EnvironmentName, SecretName, SecretScope};
use thiserror::Error;

/// A failed vault operation. No variant ever carries a secret value.
#[derive(Debug, Error)]
pub enum SecretStoreError {
    /// The vault could not be reached, is sealed, or is overloaded: a retry
    /// may succeed.
    #[error("the secret store is unavailable: {0}")]
    Unavailable(String),
    /// The vault refused Magentos's login or policy: an operator must fix the
    /// deployment.
    #[error("the secret store refused access: {0}")]
    Denied(String),
    /// The vault answered with something the client cannot interpret.
    #[error("the secret store returned an unexpected response: {0}")]
    Upstream(String),
}

/// Keeps secret values, one per scope and name.
#[async_trait]
pub trait SecretStore: Send + Sync {
    /// Writes a value and returns its new version.
    async fn write(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        value: &str,
    ) -> Result<i64, SecretStoreError>;

    /// Reads the latest value, or `None` when there is none.
    async fn read(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
    ) -> Result<Option<String>, SecretStoreError>;

    /// Deletes every version of a value. Deleting a missing one succeeds.
    async fn delete(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
    ) -> Result<(), SecretStoreError>;
}

/// Where a secret lives in the vault, relative to its mount.
///
/// A scope's base layer keeps the paths it always had, and an environment's
/// secrets sit under `env/<environment>/`. A name is upper-case and an
/// environment lower-case, so neither can shadow the other.
pub fn secret_path(
    scope: SecretScope,
    environment: Option<&EnvironmentName>,
    name: &SecretName,
) -> String {
    let owner = format!("{}/{}", scope.resource().path(), scope.id());
    match environment {
        Some(environment) => format!("{owner}/env/{environment}/{name}"),
        None => format!("{owner}/{name}"),
    }
}

#[cfg(feature = "testing")]
pub use memory::InMemorySecretStore;

#[cfg(feature = "testing")]
mod memory {
    use std::{collections::BTreeMap, sync::Mutex};

    use async_trait::async_trait;
    use magentos_contracts::{EnvironmentName, SecretName, SecretScope};

    use super::{SecretStore, SecretStoreError, secret_path};

    /// A vault in memory, for tests.
    #[derive(Debug, Default)]
    pub struct InMemorySecretStore {
        values: Mutex<BTreeMap<String, (String, i64)>>,
    }

    impl InMemorySecretStore {
        /// The value held at a path, as [`secret_path`] spells it.
        pub fn value(&self, path: &str) -> Option<String> {
            self.lock().get(path).map(|(value, _)| value.clone())
        }

        /// Every path holding a value.
        pub fn paths(&self) -> Vec<String> {
            self.lock().keys().cloned().collect()
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (String, i64)>> {
            self.values
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }

    #[async_trait]
    impl SecretStore for InMemorySecretStore {
        async fn write(
            &self,
            scope: SecretScope,
            environment: Option<&EnvironmentName>,
            name: &SecretName,
            value: &str,
        ) -> Result<i64, SecretStoreError> {
            let mut values = self.lock();
            let entry = values
                .entry(secret_path(scope, environment, name))
                .or_insert_with(|| (String::new(), 0));
            *entry = (value.to_owned(), entry.1 + 1);
            Ok(entry.1)
        }

        async fn read(
            &self,
            scope: SecretScope,
            environment: Option<&EnvironmentName>,
            name: &SecretName,
        ) -> Result<Option<String>, SecretStoreError> {
            Ok(self.value(&secret_path(scope, environment, name)))
        }

        async fn delete(
            &self,
            scope: SecretScope,
            environment: Option<&EnvironmentName>,
            name: &SecretName,
        ) -> Result<(), SecretStoreError> {
            self.lock().remove(&secret_path(scope, environment, name));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{
        EnvironmentName, OrganizationId, RepositoryId, SecretName, SecretScope,
    };
    use uuid::Uuid;

    use super::secret_path;

    #[test]
    fn a_secret_lives_under_its_scope() {
        let scope = SecretScope::Organization(OrganizationId(Uuid::nil()));
        assert_eq!(
            secret_path(scope, None, &SecretName::new("KEY").unwrap()),
            "organizations/00000000-0000-0000-0000-000000000000/KEY"
        );
    }

    #[test]
    fn an_environment_has_its_own_folder_and_the_base_keeps_its_path() {
        let scope = SecretScope::Repository(RepositoryId(Uuid::nil()));
        let name = SecretName::new("KEY").unwrap();
        let test = EnvironmentName::new("test").unwrap();
        assert_eq!(
            secret_path(scope, Some(&test), &name),
            "repositories/00000000-0000-0000-0000-000000000000/env/test/KEY"
        );
        assert_ne!(
            secret_path(scope, Some(&test), &name),
            secret_path(scope, None, &name)
        );
    }
}
