-- A task may name the agent that takes it: a person asked that agent for
-- something from the console. Only that agent may claim the task, it is
-- handed out before the agent's reservations, and the planner leaves it
-- alone. Removing the agent frees the task for anyone. Not secret; the
-- existing `record_change` trigger on `tasks` covers it.
ALTER TABLE tasks ADD COLUMN assigned_agent_id UUID REFERENCES agents(id) ON DELETE SET NULL;

CREATE INDEX tasks_assigned_agent_idx ON tasks (assigned_agent_id)
    WHERE assigned_agent_id IS NOT NULL;
