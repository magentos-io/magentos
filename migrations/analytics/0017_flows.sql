-- What happened to each flow run, from `io.magentos.flow.*.v1`: one row per
-- event (started, step advanced, blocked at a gate, finished). Derived data,
-- without the `record_change` trigger (see 0001). Rows hold names, steps and
-- timings; never a task's text. The projection is `flows`; rows are keyed by
-- the event, so a redelivery changes nothing.

CREATE TABLE fact_flow_event (
    event_id TEXT PRIMARY KEY,
    run_id UUID NOT NULL,
    task_id UUID NOT NULL,
    event_type TEXT NOT NULL CHECK (event_type IN ('started', 'step_advanced', 'blocked', 'finished')),
    flow TEXT NOT NULL,
    flow_scope TEXT,
    flow_revision BIGINT NOT NULL,
    step INTEGER NOT NULL,
    step_id TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    status TEXT NOT NULL,
    run_seconds DOUBLE PRECISION,
    occurred_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX fact_flow_event_run_idx ON fact_flow_event (run_id, occurred_at);
CREATE INDEX fact_flow_event_flow_idx ON fact_flow_event (flow, event_type);

ALTER TABLE fact_flow_event ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_flow_event USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_flow_event.task_id)
);

CREATE VIEW flow_events WITH (security_invoker = true) AS
SELECT event.event_id, event.run_id, event.task_id, task.repository_id,
       repository.project_id, NULL::uuid AS agent_id, NULL::text AS harness, NULL::text AS model,
       event.event_type, event.flow, event.flow_scope, event.step_id, event.status,
       event.run_seconds, event.occurred_at
FROM fact_flow_event event
LEFT JOIN dim_task task ON task.task_id = event.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

GRANT SELECT ON fact_flow_event, flow_events TO magentos_analytics_reader;

CREATE VIEW bi.flow_events WITH (security_invoker = true) AS SELECT * FROM flow_events;
GRANT SELECT ON bi.flow_events, fact_flow_event, flow_events TO magentos_analytics_bi;
