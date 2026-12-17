use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::DataKey;

/// A key for [`keyed_digest`].
pub type MacKey = DataKey;

/// A 256-bit digest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    /// Lower-case hexadecimal.
    pub fn hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Compares without leaking where the first difference is.
    pub fn matches(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl std::fmt::Debug for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Digest({})", &self.hex()[..8])
    }
}

/// HMAC-SHA256. Unlike a plain hash, a low-entropy value such as
/// `RUST_LOG=debug` cannot be confirmed by hashing guesses without the key.
pub fn keyed_digest(key: &MacKey, data: &[u8]) -> Digest {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.expose()).expect("HMAC takes a key of any length");
    mac.update(data);
    Digest(mac.finalize().into_bytes().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depends_on_key_and_data() {
        let (a, b) = (MacKey::generate(), MacKey::generate());
        assert!(keyed_digest(&a, b"x").matches(&keyed_digest(&a, b"x")));
        assert!(!keyed_digest(&a, b"x").matches(&keyed_digest(&b, b"x")));
        assert!(!keyed_digest(&a, b"x").matches(&keyed_digest(&a, b"y")));
    }
}
