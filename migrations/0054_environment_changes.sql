-- Environment changes: edits an agent proposes while it holds a task's lease
-- (ADR 0013). They take effect only when a person approves them, so an agent
-- that may write an environment still cannot change what the next agent
-- receives on its own.
--
-- A change names the environment it targets (and, through it, the scope), the
-- task and agent that proposed it, and one edit: set or delete a variable, or
-- ask for a secret by name, because an agent never supplies a secret's value.
-- `value` holds a variable's value, which is not secret. No column is secret.
CREATE TABLE environment_changes (
    id UUID PRIMARY KEY,
    environment_id UUID NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES tasks(id),
    agent_id UUID NOT NULL REFERENCES agents(id),
    kind TEXT NOT NULL
        CONSTRAINT environment_changes_kind_check
        CHECK (kind IN ('set_variable', 'delete_variable', 'request_secret')),
    name TEXT NOT NULL
        CONSTRAINT environment_changes_name_check CHECK (name ~ '^[A-Z_][A-Z0-9_]{0,127}$'),
    value TEXT
        CONSTRAINT environment_changes_value_check CHECK (octet_length(value) <= 65536),
    exposure TEXT NOT NULL DEFAULT 'harness'
        CONSTRAINT environment_changes_exposure_check CHECK (exposure IN ('checks', 'harness')),
    note TEXT NOT NULL DEFAULT ''
        CONSTRAINT environment_changes_note_check CHECK (char_length(note) <= 500),
    status TEXT NOT NULL DEFAULT 'pending'
        CONSTRAINT environment_changes_status_check
        CHECK (status IN ('pending', 'approved', 'rejected')),
    decided_by UUID REFERENCES users(id),
    decided_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT environment_changes_value_kind_check
        CHECK ((kind = 'set_variable') = (value IS NOT NULL))
);
CREATE INDEX environment_changes_pending_idx
    ON environment_changes (environment_id) WHERE status = 'pending';

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON environment_changes
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,environment_id,task_id,agent_id');
