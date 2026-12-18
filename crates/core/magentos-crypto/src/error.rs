/// Why a cryptographic operation failed. Never says which byte was wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    /// The data is not a well-formed envelope.
    #[error("malformed sealed data")]
    Malformed,
    /// Wrong key, altered data, or a different context.
    #[error("cannot open sealed data")]
    Open,
    /// The format version is not one this build reads.
    #[error("unknown format version {0}")]
    Version(u8),
    /// The key provider has no such key, or it was destroyed.
    #[error("unknown or destroyed key `{0}`")]
    UnknownKey(String),
    /// A delta does not lead to the root it claims.
    #[error("manifest root mismatch")]
    RootMismatch,
}
