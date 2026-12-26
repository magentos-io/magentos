-- Each split the API refused, from `io.magentos.task.split_refused.v1`: one
-- row per event, with the kind of refusal (`forbidden`: the duty, mode, or
-- lease did not allow it; `limit`: a cap was reached). Derived data, without
-- the `record_change` trigger (see 0001). Rows hold ids and a kind, never the
-- reason's text or a task's text. The projection is `split_refusals`; rows are
-- keyed by the event, so a redelivery changes nothing.

CREATE TABLE fact_split_refusal (
    event_id TEXT PRIMARY KEY,
    task_id UUID NOT NULL,
    agent_id UUID,
    kind TEXT NOT NULL CHECK (kind IN ('forbidden', 'limit')),
    occurred_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX fact_split_refusal_task_idx ON fact_split_refusal (task_id, occurred_at);

ALTER TABLE fact_split_refusal ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_split_refusal USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_split_refusal.task_id)
);

CREATE VIEW split_refusals WITH (security_invoker = true) AS
SELECT event.event_id, event.task_id, task.repository_id, repository.project_id,
       event.agent_id, NULL::text AS harness, NULL::text AS model,
       event.kind, event.occurred_at
FROM fact_split_refusal event
LEFT JOIN dim_task task ON task.task_id = event.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

GRANT SELECT ON fact_split_refusal, split_refusals TO magentos_analytics_reader;

CREATE VIEW bi.split_refusals WITH (security_invoker = true) AS SELECT * FROM split_refusals;
GRANT SELECT ON bi.split_refusals, fact_split_refusal, split_refusals TO magentos_analytics_bi;
