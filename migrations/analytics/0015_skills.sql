-- What skills were handed to which task, from
-- `io.magentos.skill.delivered.v1`: one row per skill of each delivery.
-- Derived data, without the `record_change` trigger (see 0001). The control
-- plane records a delivery when it hands the skills to the agent holding a
-- lease, so a row says what was given, never that the harness read it. Rows
-- hold names, versions, scopes and identifiers; never a skill's text. The
-- projection is `skills`; rows are keyed by the event, so a redelivery
-- changes nothing.

CREATE TABLE fact_skill_delivery (
    event_id TEXT NOT NULL,
    skill_id UUID NOT NULL,
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    skill TEXT NOT NULL,
    version INTEGER NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('project', 'repository', 'agent')),
    delivered_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (event_id, skill_id)
);

CREATE INDEX fact_skill_delivery_task_idx ON fact_skill_delivery (task_id, lease_epoch);
CREATE INDEX fact_skill_delivery_skill_idx ON fact_skill_delivery (skill, version);

ALTER TABLE fact_skill_delivery ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_skill_delivery USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_skill_delivery.task_id)
);

-- Each delivery with how the attempt it was made for ended, which is what
-- relates a skill's version to outcomes. An attempt still running has none.
CREATE VIEW skill_deliveries WITH (security_invoker = true) AS
SELECT delivery.event_id, delivery.skill_id, delivery.task_id, task.repository_id,
       repository.project_id, attempt.agent_id, attempt.harness, attempt.model,
       delivery.skill, delivery.version, delivery.scope, delivery.lease_epoch,
       attempt.outcome, delivery.delivered_at,
       EXTRACT(EPOCH FROM attempt.ended_at - attempt.claimed_at)::float8 AS duration_seconds
FROM fact_skill_delivery delivery
LEFT JOIN dim_task task ON task.task_id = delivery.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id
LEFT JOIN fact_attempt attempt
       ON attempt.task_id = delivery.task_id AND attempt.lease_epoch = delivery.lease_epoch;

GRANT SELECT ON fact_skill_delivery, skill_deliveries TO magentos_analytics_reader;

CREATE VIEW bi.skill_deliveries WITH (security_invoker = true) AS SELECT * FROM skill_deliveries;
GRANT SELECT ON bi.skill_deliveries, fact_skill_delivery, skill_deliveries
    TO magentos_analytics_bi;
