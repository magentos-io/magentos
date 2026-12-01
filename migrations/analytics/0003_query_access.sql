-- How queries read facts (docs/ANALYTICS.md, "Queries"). Two guards keep a
-- caller to its projects: the query compiler adds the scope to every query,
-- and PostgreSQL's row-level security enforces it again here, so a bug in
-- one guard never shows another project's facts.
--
-- Queries run as `magentos_analytics_reader`, which reads the query views
-- and nothing else. The service connects as the owner of the tables, which
-- RLS does not restrict, and switches to the reader for each query with
-- `SET LOCAL ROLE`. The transaction states the caller's scope in
-- `magentos.scope` (`deployment`) or `magentos.project_id`.
--
-- Roles belong to the whole PostgreSQL server, not to one database: the
-- role is created once and reused. The service's own role needs CREATEROLE
-- the first time, or an administrator creates the role beforehand.

DO $$
BEGIN
    CREATE ROLE magentos_analytics_reader NOLOGIN;
EXCEPTION
    WHEN duplicate_object OR unique_violation THEN NULL;
END;
$$;

DO $$
BEGIN
    EXECUTE format('GRANT magentos_analytics_reader TO %I', current_user);
EXCEPTION
    -- Already a member, or a superuser for whom membership is implied.
    WHEN duplicate_object OR invalid_grant_operation THEN NULL;
END;
$$;

-- Whether the current query may read facts of `project`.
CREATE FUNCTION analytics_visible(project UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT current_setting('magentos.scope', TRUE) = 'deployment'
        OR (project IS NOT NULL
            AND project = NULLIF(current_setting('magentos.project_id', TRUE), '')::uuid)
$$;

ALTER TABLE dim_project ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON dim_project USING (analytics_visible(project_id));

ALTER TABLE dim_repository ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON dim_repository USING (analytics_visible(project_id));

ALTER TABLE dim_agent_version ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON dim_agent_version USING (analytics_visible(project_id));

-- A task belongs to the project of its repository, itself guarded.
ALTER TABLE dim_task ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON dim_task USING (
    EXISTS (SELECT 1 FROM dim_repository repository
            WHERE repository.repository_id = dim_task.repository_id)
);

-- An attempt recorded before claims named the project finds it through its
-- task and repository.
ALTER TABLE fact_attempt ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_attempt USING (
    analytics_visible(COALESCE(
        project_id,
        (SELECT repository.project_id FROM dim_repository repository
         WHERE repository.repository_id = COALESCE(
             fact_attempt.repository_id,
             (SELECT task.repository_id FROM dim_task task
              WHERE task.task_id = fact_attempt.task_id)))
    ))
);

ALTER TABLE fact_change ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_change USING (
    EXISTS (SELECT 1 FROM dim_task task WHERE task.task_id = fact_change.task_id)
);

-- What the metrics measure, added at the end of the views. They now run
-- with the reader's rights, so the policies above apply through them.
CREATE OR REPLACE VIEW attempts WITH (security_invoker = true) AS
SELECT attempt.task_id, attempt.lease_epoch,
       COALESCE(attempt.repository_id, task.repository_id) AS repository_id,
       COALESCE(attempt.project_id, repository.project_id) AS project_id,
       attempt.agent_id, attempt.harness, attempt.model, attempt.attempt,
       attempt.claimed_at, attempt.proposed_at, attempt.change_id,
       attempt.ended_at, attempt.outcome, attempt.trust,
       EXTRACT(EPOCH FROM attempt.ended_at - attempt.claimed_at)::float8 AS duration_seconds,
       -- From the task's creation to its first claim.
       CASE WHEN attempt.lease_epoch = 1
            THEN EXTRACT(EPOCH FROM attempt.claimed_at - task.created_at)::float8
       END AS time_to_claim_seconds
FROM fact_attempt attempt
LEFT JOIN dim_task task ON task.task_id = attempt.task_id
LEFT JOIN dim_repository repository
       ON repository.repository_id = COALESCE(attempt.repository_id, task.repository_id);

CREATE OR REPLACE VIEW changes WITH (security_invoker = true) AS
SELECT change.change_id, change.task_id, task.repository_id, repository.project_id,
       change.agent_id, change.harness, change.model, change.lease_epoch,
       change.proposed_at, change.validated_at, change.approved_at, change.ended_at,
       change.status, change.trust,
       EXTRACT(EPOCH FROM change.ended_at - change.proposed_at)::float8 AS integration_seconds,
       -- From the task's creation to the end of this change.
       EXTRACT(EPOCH FROM change.ended_at - task.created_at)::float8 AS lead_seconds
FROM fact_change change
LEFT JOIN dim_task task ON task.task_id = change.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

ALTER VIEW dim_agent SET (security_invoker = true);
ALTER VIEW dim_agent_history SET (security_invoker = true);

GRANT USAGE ON SCHEMA public TO magentos_analytics_reader;
GRANT SELECT ON attempts, changes, fact_attempt, fact_change, dim_project, dim_repository,
                dim_task, dim_agent_version, dim_agent, dim_agent_history
    TO magentos_analytics_reader;
