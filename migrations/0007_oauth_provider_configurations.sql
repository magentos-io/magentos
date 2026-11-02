CREATE TABLE oauth_provider_configurations (
    provider TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    client_secret_id UUID REFERENCES encrypted_secrets(id),
    authorization_url TEXT NOT NULL,
    token_url TEXT NOT NULL,
    scopes JSONB NOT NULL DEFAULT '[]'::JSONB,
    redirect_uri TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE oauth_authorizations (
    state_hash TEXT PRIMARY KEY,
    user_id UUID REFERENCES users(id),
    organization_id UUID REFERENCES organizations(id),
    project_id UUID REFERENCES projects(id),
    provider TEXT NOT NULL,
    name TEXT NOT NULL,
    provider_config JSONB NOT NULL DEFAULT '{}'::JSONB,
    code_verifier_secret_id UUID NOT NULL REFERENCES encrypted_secrets(id),
    expires_at TIMESTAMPTZ NOT NULL,
    consumed_at TIMESTAMPTZ,
    completed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT oauth_authorizations_exactly_one_owner_check
        CHECK (num_nonnulls(user_id, organization_id, project_id) = 1)
);

CREATE INDEX oauth_authorizations_expiry_idx ON oauth_authorizations (expires_at)
    WHERE consumed_at IS NULL;
