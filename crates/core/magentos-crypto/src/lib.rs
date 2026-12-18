//! The one crypto component of Magentos (ADR 0020).
//!
//! Pure: no I/O but the operating system's random numbers. Adapters that need
//! I/O (OpenBao Transit, the OS keystore) live in the crates that own it and
//! implement [`KeyProvider`]. No other crate depends on the primitives.

mod anonymous;
mod context;
mod digest;
mod envelope;
mod error;
mod host;
mod keys;
mod manifest;
mod sealed;

pub use anonymous::{AnonymousKey, seal_anonymous};
pub use context::Context;
pub use digest::{Digest, MacKey, keyed_digest};
pub use envelope::{DataKey, Envelope};
pub use error::CryptoError;
pub use host::{HostKey, verify_host_signature};
pub use keys::{InMemoryKeys, KeyProvider, derive};
pub use manifest::{Delta, Manifest, Op};
pub use sealed::{RecipientKey, SealedBox, open_sealed, seal_to};
