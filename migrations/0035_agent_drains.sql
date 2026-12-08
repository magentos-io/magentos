-- Agents asked to stop taking new tasks. A row means the agent's runner,
-- told over its signal stream, lets the current task finish and claims no
-- other until the row is gone. Refusing a claim is the runner's part: a drain
-- is a request to a cooperating runner, and disabling the agent is how to
-- stop one that does not. No column is secret.
CREATE TABLE agent_drains (
    agent_id UUID PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON agent_drains
    FOR EACH ROW EXECUTE FUNCTION record_change('agent_id', 'agent_id');
