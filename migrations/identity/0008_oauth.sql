-- Connected clients: programs such as MCP clients that register themselves
-- (RFC 7591) and sign a person in through the browser (OAuth 2.1, PKCE).
-- They are public clients: no secret exists. A client nobody used for 30
-- days is deleted.
CREATE TABLE oauth_clients (
    client_id TEXT PRIMARY KEY CHECK (client_id ~ '^mcl_[0-9A-Za-z]{32}$'),
    client_name TEXT NOT NULL CHECK (btrim(client_name) <> '' AND char_length(client_name) <= 100),
    redirect_uris TEXT[] NOT NULL CHECK (cardinality(redirect_uris) BETWEEN 1 AND 10),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX oauth_clients_expires_at_idx ON oauth_clients (expires_at);
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON oauth_clients
    FOR EACH ROW EXECUTE FUNCTION record_change('client_id');

-- One authorization request of a connected client, from `/authorize` until
-- its one-time code is redeemed. The person signs in through the usual
-- provider flow (`login_attempts.oauth_authorization_id`), then, in the same
-- browser, chooses an agent and approves or refuses.
CREATE TABLE oauth_authorizations (
    id UUID PRIMARY KEY,
    client_id TEXT NOT NULL REFERENCES oauth_clients (client_id) ON DELETE CASCADE,
    redirect_uri TEXT NOT NULL,
    client_state TEXT,
    code_challenge TEXT NOT NULL,
    -- The resource (the MCP server's URL) the client asked a token for.
    resource TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    -- Set when the provider sign-in resolved an account.
    user_id UUID REFERENCES accounts (user_id),
    provider_id UUID REFERENCES identity_providers (id),
    -- SHA-256 of the secret that the callback put in the person's browser:
    -- only that browser may decide.
    browser_hash TEXT CHECK (browser_hash ~ '^[0-9a-f]{64}$'),
    agent_id UUID REFERENCES known_agents (agent_id),
    decided_at TIMESTAMPTZ,
    denied_at TIMESTAMPTZ,
    -- SHA-256 of the one-time code handed to the client, and its use.
    code_hash TEXT UNIQUE CHECK (code_hash ~ '^[0-9a-f]{64}$'),
    code_expires_at TIMESTAMPTZ,
    code_used_at TIMESTAMPTZ
);

CREATE INDEX oauth_authorizations_expires_at_idx ON oauth_authorizations (expires_at);
CREATE INDEX oauth_authorizations_client_id_idx ON oauth_authorizations (client_id);
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON oauth_authorizations
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'code_hash,browser_hash');

-- A sign-in at a provider answers exactly one of: a client, a device
-- authorization, or an authorization request of a connected client.
ALTER TABLE login_attempts
    ADD COLUMN oauth_authorization_id UUID REFERENCES oauth_authorizations (id) ON DELETE CASCADE,
    DROP CONSTRAINT login_attempts_answers_one,
    ADD CONSTRAINT login_attempts_answers_one CHECK (
        (client_redirect_uri IS NOT NULL AND client_code_challenge IS NOT NULL)::int
        + (device_authorization_id IS NOT NULL)::int
        + (oauth_authorization_id IS NOT NULL)::int = 1
    );

-- A session opened by a connected client acts as one agent of the person:
-- its access tokens are the agent's, with the person as `act`.
ALTER TABLE sessions
    ADD COLUMN agent_id UUID REFERENCES known_agents (agent_id),
    ADD COLUMN oauth_client_id TEXT REFERENCES oauth_clients (client_id) ON DELETE CASCADE,
    ADD COLUMN oauth_authorization_id UUID REFERENCES oauth_authorizations (id) ON DELETE SET NULL,
    ADD CONSTRAINT sessions_delegation_check CHECK ((agent_id IS NULL) = (oauth_client_id IS NULL));

CREATE INDEX sessions_agent_id_idx ON sessions (agent_id) WHERE agent_id IS NOT NULL;
