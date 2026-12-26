-- A split an agent proposed when the limits say `propose`: the subtasks it
-- would make, kept until a person accepts or rejects them. Nothing is created
-- until then. At most one proposal per task waits for a person. No column is
-- secret.
CREATE TABLE split_proposals (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    planning_task_id UUID REFERENCES tasks(id) ON DELETE SET NULL,
    agent_id UUID NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    subtasks JSONB NOT NULL CONSTRAINT split_proposals_subtasks_check
        CHECK (jsonb_typeof(subtasks) = 'array' AND jsonb_array_length(subtasks) > 0),
    reason TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CONSTRAINT split_proposals_status_check
        CHECK (status IN ('pending', 'accepted', 'rejected')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_at TIMESTAMPTZ,
    decided_by UUID REFERENCES users(id) ON DELETE SET NULL
);

CREATE UNIQUE INDEX split_proposals_one_pending ON split_proposals (task_id)
    WHERE status = 'pending';
CREATE INDEX split_proposals_task ON split_proposals (task_id, created_at);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON split_proposals
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,task_id,agent_id');

-- A task with a split waiting for a person is not finished when its plan
-- task is: the plan task completes at once, and with no other subtask yet
-- the parent would complete with it. It waits for the answer. (This keeps
-- the guard on a task whose flow run goes on, which 0060 added.)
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
    IF EXISTS (SELECT 1 FROM split_proposals
                WHERE task_id = NEW.parent_task_id AND status = 'pending') THEN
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
