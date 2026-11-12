-- Which client started a browser authorization. The command line (a localhost
-- listener) and the web console (a page of the API's own origin) have separate
-- redirect URIs, and the code exchange must repeat the one that began the flow.
ALTER TABLE oauth_authorizations
    ADD COLUMN client TEXT NOT NULL DEFAULT 'cli'
        CONSTRAINT oauth_authorizations_client_check CHECK (client IN ('cli', 'web'));

-- A device authorization: the console shows a short code, the operator enters
-- it at the provider in any browser, and the API polls the provider until the
-- operator agrees. The provider's device code stays on the server, encrypted;
-- the caller only ever holds this row's id.
CREATE TABLE oauth_device_authorizations (
    id UUID PRIMARY KEY,
    user_id UUID REFERENCES users(id),
    organization_id UUID REFERENCES organizations(id),
    project_id UUID REFERENCES projects(id),
    provider TEXT NOT NULL,
    name TEXT NOT NULL,
    provider_config JSONB NOT NULL DEFAULT '{}'::JSONB,
    device_code_secret_id UUID NOT NULL REFERENCES encrypted_secrets(id),
    interval_seconds INTEGER NOT NULL CHECK (interval_seconds BETWEEN 1 AND 60),
    next_poll_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT oauth_device_authorizations_exactly_one_owner_check
        CHECK (num_nonnulls(user_id, organization_id, project_id) = 1)
);

CREATE INDEX oauth_device_authorizations_expiry_idx ON oauth_device_authorizations (expires_at);

-- Polling moves `next_poll_at` on every attempt; hiding it keeps the change log
-- from growing with each poll, as an update that changes nothing visible is
-- not recorded.
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON oauth_device_authorizations
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,user_id,organization_id,project_id', 'next_poll_at,interval_seconds'
    );
