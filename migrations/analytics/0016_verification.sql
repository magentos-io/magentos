-- What agents found when they verified a change, from
-- `io.magentos.change.test_recorded.v1` (a test's final report) and
-- `io.magentos.change.agent_reviewed.v1`: one row per report, keyed by the
-- event so a redelivery changes nothing. Derived data, without the
-- `record_change` trigger (see 0001). Rows hold identifiers, results, and
-- counts, never a finding's text or a check's output. The projection is
-- `verification`.

CREATE TABLE fact_verification (
    event_id TEXT PRIMARY KEY,
    change_id UUID NOT NULL,
    task_id UUID NOT NULL,
    agent_id UUID,
    kind TEXT NOT NULL CHECK (kind IN ('test', 'review')),
    -- A test: passed or failed. A review: approved or rejected.
    outcome TEXT NOT NULL CHECK (outcome IN ('passed', 'failed', 'approved', 'rejected')),
    container BOOLEAN NOT NULL DEFAULT false,
    checks INTEGER NOT NULL DEFAULT 0,
    failed_checks INTEGER NOT NULL DEFAULT 0,
    findings INTEGER NOT NULL DEFAULT 0,
    reported_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX fact_verification_change_idx ON fact_verification (change_id);
CREATE INDEX fact_verification_at_idx ON fact_verification (reported_at);

ALTER TABLE fact_verification ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_verification USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_verification.task_id)
);

CREATE VIEW verifications WITH (security_invoker = true) AS
SELECT verification.event_id, verification.change_id, verification.task_id,
       task.repository_id, repository.project_id,
       verification.agent_id, NULL::text AS harness, NULL::text AS model,
       verification.kind, verification.outcome, verification.container,
       verification.checks, verification.failed_checks, verification.findings,
       verification.reported_at
FROM fact_verification verification
LEFT JOIN dim_task task ON task.task_id = verification.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

GRANT SELECT ON fact_verification, verifications TO magentos_analytics_reader;

CREATE VIEW bi.verifications WITH (security_invoker = true) AS SELECT * FROM verifications;
GRANT SELECT ON bi.verifications, fact_verification, verifications TO magentos_analytics_bi;
