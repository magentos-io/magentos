-- Agent keys move from the control plane to the identity service, which
-- exchanges them for access tokens. The service learns which agents exist,
-- and in which project, from the control plane's events.

-- Every change to a state table, attributed to the operation and holder that
-- made it, as in the control plane. Secret columns are never recorded.
CREATE TABLE change_log (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    transaction_id BIGINT NOT NULL,
    table_name TEXT NOT NULL,
    record_key TEXT NOT NULL,
    change_kind TEXT NOT NULL CHECK (change_kind IN ('insert', 'update', 'delete')),
    actor TEXT,
    operation TEXT,
    before_state JSONB,
    after_state JSONB,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX change_log_table_record_idx ON change_log (table_name, record_key);

-- TG_ARGV[0]: the key columns, comma separated; TG_ARGV[1]: the secret
-- columns left out of the log.
CREATE FUNCTION record_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    key_columns TEXT[] := string_to_array(TG_ARGV[0], ',');
    hidden_columns TEXT[] := string_to_array(COALESCE(TG_ARGV[1], ''), ',');
    old_row JSONB;
    new_row JSONB;
    before_state JSONB;
    after_state JSONB;
BEGIN
    IF TG_OP <> 'INSERT' THEN
        old_row := to_jsonb(OLD);
        before_state := old_row - hidden_columns;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        new_row := to_jsonb(NEW);
        after_state := new_row - hidden_columns;
    END IF;
    IF before_state = after_state THEN
        RETURN NULL;
    END IF;
    INSERT INTO change_log (
        transaction_id, table_name, record_key, change_kind, actor, operation,
        before_state, after_state
    ) VALUES (
        pg_current_xact_id()::TEXT::BIGINT,
        TG_TABLE_NAME,
        (
            SELECT string_agg(COALESCE(new_row, old_row) ->> column_name, ':' ORDER BY position)
            FROM unnest(key_columns) WITH ORDINALITY AS keys (column_name, position)
        ),
        lower(TG_OP),
        NULLIF(current_setting('magentos.actor', TRUE), ''),
        NULLIF(current_setting('magentos.operation', TRUE), ''),
        before_state,
        after_state
    );
    RETURN NULL;
END;
$$;

-- The private keys are sealed, but even sealed they stay out of the log.
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON signing_keys
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'kid', 'secret_ciphertext,secret_nonce,wrapped_key,wrapping_nonce'
    );

-- Responses of mutations, replayed for a repeated Idempotency-Key.
CREATE TABLE idempotency_keys (
    scope TEXT NOT NULL,
    key TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    response_status SMALLINT NOT NULL,
    response_body JSONB NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (scope, key)
);

-- Control plane events already applied, so a redelivery changes nothing.
CREATE TABLE consumed_events (
    event_id TEXT PRIMARY KEY,
    event_type TEXT NOT NULL,
    consumed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The control plane's agents, as its events describe them. A key of an agent
-- that is disabled or deleted exchanges for nothing.
CREATE TABLE known_agents (
    agent_id UUID PRIMARY KEY,
    project_id UUID NOT NULL,
    disabled_at TIMESTAMPTZ,
    deleted_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX known_agents_project_id_idx ON known_agents (project_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON known_agents
    FOR EACH ROW EXECUTE FUNCTION record_change('agent_id');

-- A key is `mag_<prefix>_<secret>`, as the control plane issued them: only
-- the prefix, the lookup key, and a SHA-256 of the whole key are stored.
-- Keys imported from the control plane keep their id, prefix, and hash.
CREATE TABLE agent_keys (
    id UUID PRIMARY KEY,
    agent_id UUID NOT NULL REFERENCES known_agents (agent_id),
    prefix TEXT NOT NULL UNIQUE CHECK (prefix ~ '^[0-9A-Za-z]{8}$'),
    key_hash TEXT NOT NULL CHECK (key_hash ~ '^[0-9a-f]{64}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ
);

CREATE INDEX agent_keys_agent_id_idx ON agent_keys (agent_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON agent_keys
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'key_hash');
