CREATE TABLE encrypted_secrets (
    id UUID PRIMARY KEY,
    ciphertext BYTEA NOT NULL,
    nonce BYTEA NOT NULL,
    wrapped_key BYTEA NOT NULL,
    wrapping_nonce BYTEA NOT NULL,
    algorithm TEXT NOT NULL CHECK (algorithm = 'aes-256-gcm'),
    key_version TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE connections (
    id UUID PRIMARY KEY,
    user_id UUID REFERENCES users(id),
    organization_id UUID REFERENCES organizations(id),
    project_id UUID REFERENCES projects(id),
    provider TEXT NOT NULL CHECK (provider IN ('github', 'gitlab', 'generic_git')),
    auth_method TEXT NOT NULL CHECK (auth_method IN (
        'oauth', 'personal_access_token', 'public', 'https_token', 'ssh_key'
    )),
    name TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'reconnect_required', 'revoked')),
    secret_id UUID UNIQUE REFERENCES encrypted_secrets(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT connections_exactly_one_owner_check
        CHECK (num_nonnulls(user_id, organization_id, project_id) = 1),
    CONSTRAINT connections_auth_secret_check
        CHECK (
            (auth_method = 'public' AND secret_id IS NULL)
            OR (auth_method <> 'public' AND secret_id IS NOT NULL)
        ),
    CONSTRAINT connections_provider_auth_check
        CHECK (
            (provider IN ('github', 'gitlab') AND auth_method IN ('oauth', 'personal_access_token'))
            OR (provider = 'generic_git' AND auth_method IN ('public', 'https_token', 'ssh_key'))
        )
);

CREATE UNIQUE INDEX connections_user_name_idx
    ON connections (user_id, name) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX connections_organization_name_idx
    ON connections (organization_id, name) WHERE organization_id IS NOT NULL;
CREATE UNIQUE INDEX connections_project_name_idx
    ON connections (project_id, name) WHERE project_id IS NOT NULL;
