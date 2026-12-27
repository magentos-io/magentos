-- The loop (a versioned document, see `magentos_domain::loop_def`) an attempt
-- runs, pinned when the task is claimed so that editing the document never
-- changes an attempt in flight. One row per lease epoch. No column is secret.
CREATE TABLE attempt_loops (
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    loop_name TEXT NOT NULL,
    loop_scope TEXT,
    loop_revision BIGINT NOT NULL CONSTRAINT attempt_loops_revision_check CHECK (loop_revision >= 0),
    loop JSONB NOT NULL CONSTRAINT attempt_loops_loop_check CHECK (jsonb_typeof(loop) = 'object'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, lease_epoch)
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON attempt_loops
    FOR EACH ROW EXECUTE FUNCTION record_change('task_id,lease_epoch', 'task_id');
