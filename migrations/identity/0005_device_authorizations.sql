-- Signing in a device that has no browser (RFC 8628): it shows a short user
-- code, the person enters it at the service's device page and signs in there,
-- and the device polls the token endpoint until they did.

-- One device sign-in. Short-lived, so it is kept out of the change log;
-- expired rows are deleted.
CREATE TABLE device_authorizations (
    id UUID PRIMARY KEY,
    -- SHA-256 of the device code the device polls with.
    device_code_hash TEXT NOT NULL UNIQUE,
    -- What the person types: 8 letters without vowels, shown as XXXX-XXXX.
    user_code TEXT NOT NULL UNIQUE CHECK (user_code ~ '^[BCDFGHJKLMNPQRSTVWXZ]{8}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    -- Seconds the device waits between polls; polling faster raises it.
    interval_seconds INTEGER NOT NULL CHECK (interval_seconds > 0),
    last_polled_at TIMESTAMPTZ,
    -- Set once the person signed in, or was refused.
    user_id UUID REFERENCES accounts (user_id),
    provider_id UUID REFERENCES identity_providers (id),
    approved_at TIMESTAMPTZ,
    denied_at TIMESTAMPTZ,
    denied_reason TEXT,
    -- Set when the device got its tokens: they are handed out once.
    redeemed_at TIMESTAMPTZ,
    CHECK (approved_at IS NULL OR (user_id IS NOT NULL AND provider_id IS NOT NULL)),
    CHECK (approved_at IS NULL OR denied_at IS NULL)
);

CREATE INDEX device_authorizations_expires_at_idx ON device_authorizations (expires_at);

-- A sign-in at a provider now answers either a client, with a one-time
-- code at its redirect, or a device authorization.
ALTER TABLE login_attempts
    ALTER COLUMN client_redirect_uri DROP NOT NULL,
    ALTER COLUMN client_code_challenge DROP NOT NULL,
    ADD COLUMN device_authorization_id UUID
        REFERENCES device_authorizations (id) ON DELETE CASCADE,
    ADD CONSTRAINT login_attempts_answers_one CHECK (
        (client_redirect_uri IS NOT NULL AND client_code_challenge IS NOT NULL)
        <> (device_authorization_id IS NOT NULL)
    );
