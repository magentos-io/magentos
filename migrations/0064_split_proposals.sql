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
