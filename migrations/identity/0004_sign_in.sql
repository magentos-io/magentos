-- Signing in through identity providers (OIDC), and the sessions that keep a
-- person signed in.

-- An identity provider people sign in through. Providers of the deployment
-- come from its providers file (`managed_by = 'config'`), reconciled at
-- startup by their slug; organizations will manage their own later.
CREATE TABLE identity_providers (
    id UUID PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    kind TEXT NOT NULL CHECK (kind IN ('oidc')),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    managed_by TEXT NOT NULL CHECK (managed_by IN ('config')),
    -- Issuer, client id, scopes, provisioning: never a secret, which stays in
    -- the environment or a file the providers file names.
    config JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON identity_providers
    FOR EACH ROW EXECUTE FUNCTION record_change('id');

-- What a user may do across the deployment, before organization roles.
ALTER TABLE accounts
    ADD COLUMN instance_role TEXT NOT NULL DEFAULT 'member'
        CHECK (instance_role IN ('admin', 'member'));

-- Who a person is at a provider: its stable subject, never their email. An
-- identity is linked to one account, on the first sign-in that claims an
-- invitation; afterwards only the (provider, subject) pair signs in.
CREATE TABLE linked_identities (
    provider_id UUID NOT NULL REFERENCES identity_providers (id),
    subject TEXT NOT NULL,
    user_id UUID NOT NULL REFERENCES accounts (user_id),
    email TEXT,
    linked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_signed_in_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (provider_id, subject)
);

CREATE INDEX linked_identities_user_id_idx ON linked_identities (user_id);
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON linked_identities
    FOR EACH ROW EXECUTE FUNCTION record_change('provider_id,subject');

-- One sign-in in flight: what the provider must send back, and what the
-- client that started it must prove to get its tokens. Short-lived and
-- single-use, so it is kept out of the change log; expired rows are deleted.
CREATE TABLE login_attempts (
    id UUID PRIMARY KEY,
    -- SHA-256 of the state sent to the provider.
    state_hash TEXT NOT NULL UNIQUE,
    provider_id UUID NOT NULL REFERENCES identity_providers (id),
    nonce TEXT NOT NULL,
    pkce_verifier TEXT NOT NULL,
    -- Where, and with which state, the client wants the one-time code.
    client_redirect_uri TEXT NOT NULL,
    client_state TEXT,
    client_code_challenge TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    -- Set when the provider's callback arrives: a state answers once.
    completed_at TIMESTAMPTZ,
    user_id UUID REFERENCES accounts (user_id),
    -- SHA-256 of the one-time code handed to the client, and its use.
    code_hash TEXT UNIQUE,
    code_expires_at TIMESTAMPTZ,
    code_used_at TIMESTAMPTZ
);

CREATE INDEX login_attempts_expires_at_idx ON login_attempts (expires_at);

-- A person signed in: a refresh token `mis_<prefix>_<secret>` that exchanges
-- for access tokens. Each refresh replaces the secret; presenting the one it
-- replaced means it was copied, and ends the session.
CREATE TABLE sessions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES accounts (user_id),
    provider_id UUID NOT NULL REFERENCES identity_providers (id),
    prefix TEXT NOT NULL UNIQUE CHECK (prefix ~ '^[0-9A-Za-z]{8}$'),
    token_hash TEXT NOT NULL CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    previous_token_hash TEXT CHECK (previous_token_hash ~ '^[0-9a-f]{64}$'),
    user_agent TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    refreshed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Unused this long, or simply this old, the session ends.
    idle_expires_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    revoked_reason TEXT CHECK (revoked_reason IN ('logout', 'reused', 'account_disabled'))
);

CREATE INDEX sessions_user_id_idx ON sessions (user_id);
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON sessions
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'token_hash,previous_token_hash');
