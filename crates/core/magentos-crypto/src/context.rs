/// What a ciphertext is bound to: it opens only for the same context.
///
/// A domain string keeps one use from opening another's data, and each part
/// is length-prefixed so `("ab", "c")` and `("a", "bc")` differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context(Vec<u8>);

impl Context {
    /// A context in a domain, such as `io.magentos.secret`.
    pub fn new(domain: &str) -> Self {
        Self(Vec::new()).with(domain)
    }

    /// Adds one more thing the ciphertext is bound to.
    #[must_use]
    pub fn with(mut self, part: impl AsRef<str>) -> Self {
        let part = part.as_ref().as_bytes();
        self.0
            .extend_from_slice(&u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
        self.0.extend_from_slice(part);
        self
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}
