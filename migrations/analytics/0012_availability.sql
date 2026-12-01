-- What runner hosts' slots were doing, from
-- `io.magentos.runner_host.availability_reported.v1`: one row per slot of
-- each report, which the control plane records only when a host's
-- availability changed. Derived data, without the `record_change` trigger
-- (see 0001). Every row is `reported`: the runner said so, the server did not
-- witness it, and no decision rests on it (docs/adr/0004). Rows carry the
-- slot agent's project, which the control plane adds, for row-level security.

CREATE TABLE fact_availability (
    host_id UUID NOT NULL,
    -- The report's place among the host's events.
    sequence BIGINT NOT NULL,
    agent_id UUID NOT NULL,
    project_id UUID NOT NULL,
    at TIMESTAMPTZ NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('busy', 'idle')),
    task_id UUID,
    busy_until TIMESTAMPTZ,
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (host_id, sequence, agent_id)
);

CREATE INDEX fact_availability_at_idx ON fact_availability (at);
CREATE INDEX fact_availability_host_idx ON fact_availability (host_id, at);

ALTER TABLE fact_availability ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_availability USING (analytics_visible(project_id));

CREATE VIEW availability WITH (security_invoker = true) AS
SELECT slot.project_id, slot.agent_id, agent.harness, agent.model, slot.host_id, slot.at,
       slot.state, slot.task_id, slot.busy_until, slot.trust
FROM fact_availability slot
LEFT JOIN dim_agent agent ON agent.agent_id = slot.agent_id;

GRANT SELECT ON fact_availability, availability TO magentos_analytics_reader;

CREATE VIEW bi.availability WITH (security_invoker = true) AS SELECT * FROM availability;
GRANT SELECT ON bi.availability TO magentos_analytics_bi;
GRANT SELECT ON fact_availability, availability TO magentos_analytics_bi;
