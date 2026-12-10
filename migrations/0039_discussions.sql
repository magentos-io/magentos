-- Discussions (docs/RUNNER.md, "Discussions"): a person talks with one agent
-- before there is a ticket. A discussion is a task of kind 'discussion',
-- assigned to that agent, worked read-only and kept off boards. When the agent
-- understands what should change it proposes a ticket; a person accepting it
-- creates the work task and closes the discussion. A discussion released
-- without an accepted ticket closes as cancelled, so it is never taken again.
-- No column is secret: the existing `record_change` trigger on `tasks` covers
-- `kind`, and `ticket_proposals` gets its own.
ALTER TABLE tasks ADD COLUMN kind TEXT NOT NULL DEFAULT 'work'
    CONSTRAINT tasks_kind_check CHECK (kind IN ('work', 'discussion'));

CREATE TABLE ticket_proposals (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    agent_id UUID NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    lease_epoch BIGINT NOT NULL,
    spec JSONB NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CONSTRAINT ticket_proposals_status_check
        CHECK (status IN ('pending', 'accepted', 'superseded', 'dismissed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_at TIMESTAMPTZ,
    decided_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_task_id UUID REFERENCES tasks(id) ON DELETE SET NULL
);

-- At most one proposal of a discussion waits for a person.
CREATE UNIQUE INDEX ticket_proposals_one_pending ON ticket_proposals (task_id)
    WHERE status = 'pending';
CREATE INDEX ticket_proposals_task ON ticket_proposals (task_id, created_at);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON ticket_proposals
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'id,task_id,agent_id');
