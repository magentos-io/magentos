use std::{collections::BTreeMap, sync::Mutex};

use async_trait::async_trait;
use hkdf::Hkdf;
use sha2::Sha256;

use crate::{Context, CryptoError, DataKey, Envelope};

/// A key derived from `secret` for one purpose (`info`), so one master key
/// serves many uses without any of them opening another's data.
pub fn derive(secret: &DataKey, info: &str) -> DataKey {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(None, secret.expose())
        .expand(info.as_bytes(), &mut out)
        .expect("32 bytes is a valid HKDF length");
    DataKey::from_bytes(out)
}

/// Where key-encryption keys live: OpenBao Transit, a local key, or memory.
///
/// A provider wraps data keys under a named key and can destroy the key,
/// which erases everything wrapped under it (crypto-shredding).
#[async_trait]
pub trait KeyProvider: Send + Sync {
    /// Wraps a data key under the named key, bound to `context`.
    async fn wrap(
        &self,
        key: &str,
        context: &Context,
        data: &DataKey,
    ) -> Result<Envelope, CryptoError>;

    /// Unwraps a data key.
    async fn unwrap(
        &self,
        key: &str,
        context: &Context,
        wrapped: &Envelope,
    ) -> Result<DataKey, CryptoError>;

    /// Makes a new version of the key; older wrapped keys still open.
    async fn rotate(&self, key: &str) -> Result<(), CryptoError>;

    /// Destroys the key and with it every key wrapped under it.
    async fn destroy(&self, key: &str) -> Result<(), CryptoError>;
}

/// Keys in memory, for tests and for the local development stack.
#[derive(Default)]
pub struct InMemoryKeys {
    keys: Mutex<BTreeMap<String, DataKey>>,
}

impl InMemoryKeys {
    fn key(&self, name: &str) -> Result<DataKey, CryptoError> {
        self.keys
            .lock()
            .expect("key map")
            .get(name)
            .cloned()
            .ok_or_else(|| CryptoError::UnknownKey(name.to_owned()))
    }
}

#[async_trait]
impl KeyProvider for InMemoryKeys {
    async fn wrap(
        &self,
        key: &str,
        context: &Context,
        data: &DataKey,
    ) -> Result<Envelope, CryptoError> {
        let kek = self
            .keys
            .lock()
            .expect("key map")
            .entry(key.to_owned())
            .or_insert_with(DataKey::generate)
            .clone();
        Ok(Envelope::seal(&kek, context, data.expose()))
    }

    async fn unwrap(
        &self,
        key: &str,
        context: &Context,
        wrapped: &Envelope,
    ) -> Result<DataKey, CryptoError> {
        let bytes = wrapped.open(&self.key(key)?, context)?;
        let bytes: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| CryptoError::Malformed)?;
        Ok(DataKey::from_bytes(bytes))
    }

    async fn rotate(&self, key: &str) -> Result<(), CryptoError> {
        self.key(key).map(|_| ())
    }

    async fn destroy(&self, key: &str) -> Result<(), CryptoError> {
        self.keys.lock().expect("key map").remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_keys_differ_by_purpose() {
        let master = DataKey::generate();
        assert_eq!(derive(&master, "a").expose(), derive(&master, "a").expose());
        assert_ne!(derive(&master, "a").expose(), derive(&master, "b").expose());
    }

    #[tokio::test]
    async fn destroying_a_key_erases_what_it_wrapped() {
        let provider = InMemoryKeys::default();
        let context = Context::new("io.magentos.secret").with("org-1");
        let data = DataKey::generate();
        let wrapped = provider.wrap("org-1", &context, &data).await.unwrap();
        let back = provider.unwrap("org-1", &context, &wrapped).await.unwrap();
        assert_eq!(back.expose(), data.expose());

        provider.destroy("org-1").await.unwrap();
        assert_eq!(
            provider
                .unwrap("org-1", &context, &wrapped)
                .await
                .map(|_| ()),
            Err(CryptoError::UnknownKey("org-1".into()))
        );
    }
}
