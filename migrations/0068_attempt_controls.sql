-- What people decided about an attempt in flight (pause, gates, an edited
-- loop), one row per lease epoch. The runner reads it from its signals and
-- applies it at module boundaries. No column is secret.
CREATE TABLE attempt_controls (
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    paused BOOLEAN NOT NULL DEFAULT FALSE,
    approved TEXT[] NOT NULL DEFAULT '{}',
    rejected TEXT[] NOT NULL DEFAULT '{}',
    edited_loop JSONB CONSTRAINT attempt_controls_loop_check
        CHECK (edited_loop IS NULL OR jsonb_typeof(edited_loop) = 'object'),
    revision BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, lease_epoch)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON attempt_controls
    FOR EACH ROW EXECUTE FUNCTION record_change('task_id,lease_epoch', 'task_id');
