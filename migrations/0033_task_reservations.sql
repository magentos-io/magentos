-- Reservations: the planner (`magentos-worker`) matches each project's ready
-- tasks to runner slots under its placement policy, and reserves a task for
-- the agent whose slot should take it. `task_next` hands an agent its
-- reservations first, and skips tasks reserved for others until their
-- reservation expires; a claim, by anyone, ends it.
--
-- `expires_at` is short: the planner renews every reservation it keeps on
-- each round, so a stopped planner leaves agents to pick first come, first
-- served within a minute. A renewal alone changes nothing that matters, so
-- `expires_at` is left out of the change log; a reservation made, moved, or
-- ended is logged. No column is secret.
CREATE TABLE task_reservations (
    task_id UUID PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    agent_id UUID NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    host_id UUID REFERENCES runner_hosts(id) ON DELETE SET NULL,
    policy_version INTEGER NOT NULL
        CONSTRAINT task_reservations_policy_version_check CHECK (policy_version >= 0),
    cost JSONB NOT NULL
        CONSTRAINT task_reservations_cost_check CHECK (jsonb_typeof(cost) = 'object'),
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX task_reservations_agent_idx ON task_reservations (agent_id, expires_at);
CREATE INDEX task_reservations_project_idx ON task_reservations (project_id);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON task_reservations
    FOR EACH ROW EXECUTE FUNCTION record_change('task_id', 'task_id,project_id,agent_id', 'expires_at');

-- When the current holder claimed the task, so the planner can tell when a
-- busy slot should free: the claim time plus the expected duration. Unknown
-- for leases granted before this column.
ALTER TABLE leases ADD COLUMN acquired_at TIMESTAMPTZ;
