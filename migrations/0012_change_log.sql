-- The change log is the book of every row modification. Row triggers write it,
-- so foreign-key cascades, bulk deletes, and manual SQL cannot bypass it, and it
-- commits or rolls back with the change it records. `events` stays the record
-- of domain intent that feeds the outbox; this table records resulting state.
--
-- It has no foreign keys because it must outlive what it describes. A change is
-- filed under `resources`: the row's own UUID and those it references, so a
-- tag shows up in its task's history and a detached repository in its
-- connection's history.
CREATE TABLE change_log (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    transaction_id BIGINT NOT NULL,
    table_name TEXT NOT NULL,
    record_key TEXT NOT NULL,
    change_kind TEXT NOT NULL CHECK (change_kind IN ('insert', 'update', 'delete')),
    resources UUID[] NOT NULL,
    actor UUID,
    request_id TEXT,
    operation TEXT,
    before_state JSONB,
    after_state JSONB,
    CONSTRAINT change_log_states_match_kind_check CHECK (
        (change_kind = 'insert' AND before_state IS NULL AND after_state IS NOT NULL)
        OR (change_kind = 'update' AND before_state IS NOT NULL AND after_state IS NOT NULL)
        OR (change_kind = 'delete' AND before_state IS NOT NULL AND after_state IS NULL)
    )
);

CREATE INDEX change_log_resources_idx ON change_log USING GIN (resources);
CREATE INDEX change_log_occurred_at_idx ON change_log (occurred_at);
CREATE INDEX change_log_actor_idx ON change_log (actor) WHERE actor IS NOT NULL;
CREATE INDEX change_log_request_id_idx ON change_log (request_id) WHERE request_id IS NOT NULL;

-- Trigger arguments, each a comma-separated column list:
--   0: columns that identify the row, joined with ':' into `record_key`
--   1: UUID columns that file the change under a resource
--   2: columns never copied into the log, because they hold secret material
--
-- Reference columns are read from both row versions so that a detached parent
-- still sees the change. Updates that alter nothing visible are not recorded.
CREATE FUNCTION record_change() RETURNS trigger LANGUAGE plpgsql AS $$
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
        actor, request_id, operation, before_state, after_state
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
        NULLIF(current_setting('magentos.actor', TRUE), '')::UUID,
        NULLIF(current_setting('magentos.request_id', TRUE), ''),
        NULLIF(current_setting('magentos.operation', TRUE), ''),
        before_state,
        after_state
    );
    RETURN NULL;
END;
$$;

-- Application code cannot rewrite history. A role that owns the table can still
-- drop this trigger, so it guards against mistakes, not against a database admin.
CREATE FUNCTION reject_change_log_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'change_log is append-only' USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER change_log_append_only BEFORE UPDATE OR DELETE ON change_log
    FOR EACH ROW EXECUTE FUNCTION reject_change_log_rewrite();
CREATE TRIGGER change_log_no_truncate BEFORE TRUNCATE ON change_log
    FOR EACH STATEMENT EXECUTE FUNCTION reject_change_log_rewrite();

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON organizations
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON users
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON projects
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,organization_id,user_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON repositories
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id,connection_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON tasks
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,repository_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON leases
    FOR EACH ROW EXECUTE FUNCTION record_change('resource_type,resource_id', 'resource_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON task_external_links
    FOR EACH ROW EXECUTE FUNCTION record_change('task_id', 'task_id,connection_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON task_dependencies
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'task_id,depends_on_task_id', 'task_id,depends_on_task_id'
    );
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON connections
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,user_id,organization_id,project_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON groups
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,organization_id,parent_group_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON group_members
    FOR EACH ROW EXECUTE FUNCTION record_change('group_id,user_id', 'group_id,user_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON resource_tags
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,project_id,repository_id,task_id');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON oauth_provider_configurations
    FOR EACH ROW EXECUTE FUNCTION record_change('provider', 'client_secret_id');

-- Secret tables record that a change happened, never the material itself. The
-- OAuth state hash is the primary key of a live authorization, so the row is
-- identified by its verifier secret instead.
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON encrypted_secrets
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id', 'ciphertext,nonce,wrapped_key,wrapping_nonce'
    );
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON oauth_authorizations
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'code_verifier_secret_id', 'user_id,organization_id,project_id', 'state_hash'
    );
