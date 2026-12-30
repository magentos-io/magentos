-- The loop each attempt ran, from `io.magentos.task.loop_selected.v1`: one row
-- per lease, keyed so that a redelivery changes nothing. Derived data, without
-- the `record_change` trigger (see 0001). Rows hold names and numbers, never
-- the reasons' text. The projection is `attempt_loops`.

CREATE TABLE fact_attempt_loop (
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    loop_name TEXT NOT NULL,
    loop_revision BIGINT NOT NULL,
    selected_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (task_id, lease_epoch)
);

CREATE INDEX fact_attempt_loop_name_idx ON fact_attempt_loop (loop_name);

ALTER TABLE fact_attempt_loop ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_attempt_loop USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_attempt_loop.task_id)
);

GRANT SELECT ON fact_attempt_loop TO magentos_analytics_reader;
GRANT SELECT ON fact_attempt_loop TO magentos_analytics_bi;
