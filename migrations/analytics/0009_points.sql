-- OpenTelemetry metric points agents send to the OTLP receiver
-- (docs/ANALYTICS.md, "OpenTelemetry"). Derived data, without the
-- `record_change` trigger (see 0001). Every point is `reported`: no decision
-- rests on it (docs/adr/0004). Points and their raw events are kept for the
-- retention the service is configured with, then deleted.

CREATE TABLE fact_point (
    agent_id UUID NOT NULL,
    event_id UUID NOT NULL,
    -- The point's place in its export.
    ordinal INTEGER NOT NULL,
    project_id UUID NOT NULL,
    name TEXT NOT NULL,
    unit TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL CHECK (kind IN ('gauge', 'sum', 'histogram')),
    service TEXT,
    at TIMESTAMPTZ NOT NULL,
    value FLOAT8 NOT NULL,
    count FLOAT8,
    attributes JSONB NOT NULL DEFAULT '{}',
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (agent_id, event_id, ordinal)
);

CREATE INDEX fact_point_at_idx ON fact_point (at);
CREATE INDEX fact_point_name_idx ON fact_point (name, at);

ALTER TABLE fact_point ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_point USING (analytics_visible(project_id));

CREATE VIEW points WITH (security_invoker = true) AS
SELECT point.project_id, point.agent_id, agent.harness, agent.model, point.name, point.unit,
       point.kind, point.service, point.at, point.value, point.count, point.trust
FROM fact_point point
LEFT JOIN dim_agent agent ON agent.agent_id = point.agent_id;

GRANT SELECT ON fact_point, points TO magentos_analytics_reader;
