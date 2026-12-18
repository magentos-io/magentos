# One crypto component

Four places each hold their own encryption: connection credentials
(`SecretCipher`), identity signing keys (`SecretBox`), token signing, and the
CLI's keyring.

## Decision

`magentos-crypto` (core, no I/O) owns envelopes, public-key sealing,
signatures, certificates, keyed digests, manifests, and a `KeyProvider` trait.
Adapters live where the I/O is: Transit in `magentos-providers`, the OS keystore
in `magentos-client`. No other crate depends on the primitives, and an
architecture test says so. Records carry a format version and key id, and the
old AES-GCM format stays readable.

## Consequences

Parcels, caches, artifacts, and later mTLS reuse it instead of adding more.
