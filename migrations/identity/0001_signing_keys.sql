-- The identity service's own database, `magentos_identity`. Only the
-- identity service connects to it: other services verify its tokens with the
-- keys it publishes and learn about its changes from events.

-- Ed25519 keys that sign access tokens, newest last. A key is published as
-- soon as it is created, and signs from `signs_from`, which leaves verifiers
-- time to fetch it first. A key stays published until every token it signed
-- has expired, and is then deleted. The private key is stored only sealed
-- with the service's root key.
CREATE TABLE signing_keys (
    kid TEXT PRIMARY KEY CHECK (kid ~ '^[0-9A-Za-z_-]{1,64}$'),
    public_jwk JSONB NOT NULL,
    secret_ciphertext BYTEA NOT NULL,
    secret_nonce BYTEA NOT NULL,
    wrapped_key BYTEA NOT NULL,
    wrapping_nonce BYTEA NOT NULL,
    key_version TEXT NOT NULL,
    signs_from TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX signing_keys_signs_from_idx ON signing_keys (signs_from);
