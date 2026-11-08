-- Agents and their API tokens. An agent belongs to one project and may only
-- read and work on that project's tasks. Its identity comes from its token,
-- never from a request body, and becomes the holder of the leases it takes.
--
-- `leases.holder_id` and `changes.proposed_by` get no foreign key to `agents`:
-- lease and change history must outlive the agent that made it.
CREATE TABLE agents (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id),
    name TEXT NOT NULL CHECK (btrim(name) <> '' AND char_length(name) <= 100),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    disabled_at TIMESTAMPTZ,
    UNIQUE (project_id, name)
);

-- A token is `mag_<prefix>_<secret>`. Only the prefix, which is the lookup key,
-- and a SHA-256 of the whole token are stored. The token is high-entropy
-- random, so a slow password hash would add nothing.
CREATE TABLE agent_tokens (
    id UUID PRIMARY KEY,
    agent_id UUID NOT NULL REFERENCES agents(id),
    prefix TEXT NOT NULL UNIQUE CHECK (prefix ~ '^[0-9A-Za-z]{8}$'),
    token_hash TEXT NOT NULL CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ
);

CREATE INDEX agent_tokens_agent_id_idx ON agent_tokens (agent_id);

-- Who acted: an operator (whose `actor` is the user they said they act as), an
-- agent (whose `actor` is the agent), or the worker. NULL for manual SQL and
-- for rows written before authentication existed.
ALTER TABLE change_log
    ADD COLUMN actor_kind TEXT CHECK (actor_kind IN ('operator', 'agent', 'worker'));

CREATE INDEX change_log_actor_kind_idx ON change_log (actor_kind) WHERE actor_kind IS NOT NULL;

-- Same as in 0012, plus `magentos.actor_kind`.
CREATE OR REPLACE FUNCTION record_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    key_columns TEXT[] := string_to_array(TG_ARGV[0], ',');
    reference_columns TEXT[] := string_to_array(TG_ARGV[1], ',');
    hidden_columns TEXT[] := string_to_array(COALESCE(TG_ARGV[2], ''), ',');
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
        transaction_id, table_name, record_key, change_kind, resources,
        actor_kind, actor, request_id, operation, before_state, after_state
    ) VALUES (
        pg_current_xact_id()::TEXT::BIGINT,
        TG_TABLE_NAME,
        (
            SELECT string_agg(COALESCE(new_row, old_row) ->> column_name, ':' ORDER BY position)
            FROM unnest(key_columns) WITH ORDINALITY AS keys (column_name, position)
        ),
        lower(TG_OP),
        COALESCE((
            SELECT array_agg(DISTINCT reference::UUID)
            FROM unnest(reference_columns) AS column_name
            CROSS JOIN LATERAL (
                VALUES (old_row ->> column_name), (new_row ->> column_name)
            ) AS versions (reference)
            WHERE reference IS NOT NULL
        ), '{}'),
        -- Transaction-local settings read back as '' once they have been reset.
        NULLIF(current_setting('magentos.actor_kind', TRUE), ''),
        NULLIF(current_setting('magentos.actor', TRUE), '')::UUID,
        NULLIF(current_setting('magentos.request_id', TRUE), ''),
        NULLIF(current_setting('magentos.operation', TRUE), ''),
        before_state,
        after_state
    );
    RETURN NULL;
END;
$$;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON agents
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id');
-- The hash is secret material: the log records that a token changed, never it.
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON agent_tokens
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,agent_id', 'token_hash');
