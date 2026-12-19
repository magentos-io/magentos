-- Flow runs: a flow (a versioned document, see `magentos_domain::flow`) applied
-- to a root task. The run pins the flow document it started with, so editing a
-- flow never changes a run in flight. The root task becomes a container: each
-- step creates a task under it, and the root completes with its subtasks.
--
-- `flow_run_tasks` lists the task each step made and the attempt it was.
-- No column is secret.
CREATE TABLE flow_runs (
    id UUID PRIMARY KEY,
    root_task_id UUID NOT NULL UNIQUE REFERENCES tasks(id) ON DELETE CASCADE,
    flow_name TEXT NOT NULL,
    flow_scope TEXT NOT NULL CONSTRAINT flow_runs_scope_check
        CHECK (flow_scope IN ('builtin', 'deployment', 'organization', 'project', 'repository')),
    flow_scope_id UUID,
    flow_revision BIGINT NOT NULL CONSTRAINT flow_runs_revision_check CHECK (flow_revision >= 0),
    flow JSONB NOT NULL CONSTRAINT flow_runs_flow_check CHECK (jsonb_typeof(flow) = 'object'),
    step INTEGER NOT NULL CONSTRAINT flow_runs_step_check CHECK (step >= 0),
    attempt INTEGER NOT NULL DEFAULT 1 CONSTRAINT flow_runs_attempt_check CHECK (attempt >= 1),
    status TEXT NOT NULL CONSTRAINT flow_runs_status_check
        CHECK (status IN ('running', 'waiting_approval', 'completed', 'stopped')),
    started_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX flow_runs_active_idx ON flow_runs (status) WHERE status = 'running';

CREATE TABLE flow_run_tasks (
    run_id UUID NOT NULL REFERENCES flow_runs(id) ON DELETE CASCADE,
    step INTEGER NOT NULL,
    attempt INTEGER NOT NULL,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (run_id, step, attempt)
);
CREATE INDEX flow_run_tasks_task_idx ON flow_run_tasks (task_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON flow_runs
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,root_task_id', 'flow');
CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON flow_run_tasks
    FOR EACH ROW EXECUTE FUNCTION record_change('run_id,step,attempt', 'run_id,task_id');

-- A root task whose flow is still running does not complete when its last
-- subtask does: the next step's task does not exist yet. The flow's own
-- sweep finishes it (`magentos_storage::flows`).
CREATE OR REPLACE FUNCTION rollup_task_parent() RETURNS trigger AS $$
DECLARE
    open_children INTEGER;
    done_children INTEGER;
BEGIN
    IF NEW.parent_task_id IS NULL OR NEW.status NOT IN ('completed', 'cancelled') THEN
        RETURN NEW;
    END IF;
    IF EXISTS (SELECT 1 FROM flow_runs
                WHERE root_task_id = NEW.parent_task_id
                  AND status IN ('running', 'waiting_approval')) THEN
        RETURN NEW;
    END IF;
    SELECT count(*) FILTER (WHERE status NOT IN ('completed', 'cancelled')),
           count(*) FILTER (WHERE status = 'completed')
      INTO open_children, done_children
      FROM tasks WHERE parent_task_id = NEW.parent_task_id;
    IF open_children = 0 THEN
        UPDATE tasks
           SET status = CASE WHEN done_children > 0 THEN 'completed' ELSE 'cancelled' END,
               version = version + 1
         WHERE id = NEW.parent_task_id
           AND status NOT IN ('completed', 'cancelled');
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
