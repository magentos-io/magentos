-- Direct SQL access for BI tools (docs/ANALYTICS.md, "BI access"): the
-- `bi` schema's views, read by `magentos_analytics_bi`, and limited by the
-- same row-level security as the service's queries.
--
-- The service's reader states the caller's scope in settings, which any
-- session may set itself. So the settings count only for the reader; any
-- other role sees the projects `bi_grants` gives a role its login is a
-- member of, and a login cannot change who it is.

DO $$
BEGIN
    CREATE ROLE magentos_analytics_bi NOLOGIN;
EXCEPTION
    WHEN duplicate_object OR unique_violation THEN NULL;
END;
$$;

DO $$
BEGIN
    EXECUTE format('GRANT magentos_analytics_bi TO %I WITH ADMIN OPTION', current_user);
EXCEPTION
    WHEN duplicate_object OR invalid_grant_operation THEN NULL;
END;
$$;

-- Which roles see which projects; a NULL project is every project. State
-- people change, with the `record_change` trigger.
CREATE TABLE bi_grants (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    role_name TEXT NOT NULL CHECK (btrim(role_name) <> ''),
    project_id UUID,
    granted_by TEXT,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX bi_grants_unique_idx
    ON bi_grants (role_name, COALESCE(project_id, '00000000-0000-0000-0000-000000000000'));

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON bi_grants
    FOR EACH ROW EXECUTE FUNCTION record_change('id');

-- Whether the session's login may read `project` through a grant. It runs
-- as the owner to read `bi_grants`, and asks about `session_user`, which
-- `SET ROLE` does not change.
CREATE FUNCTION bi_visible(project UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT 1 FROM bi_grants grantee
        WHERE (grantee.project_id IS NULL OR grantee.project_id = project)
          AND grantee.role_name IN (
              SELECT rolname FROM pg_roles WHERE pg_has_role(session_user, oid, 'MEMBER')
          )
    )
$$;

CREATE OR REPLACE FUNCTION analytics_visible(project UUID) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN current_user = 'magentos_analytics_reader' THEN
        current_setting('magentos.scope', TRUE) = 'deployment'
        OR (project IS NOT NULL
            AND project = NULLIF(current_setting('magentos.project_id', TRUE), '')::uuid)
    ELSE project IS NOT NULL AND bi_visible(project)
    END
$$;

CREATE SCHEMA bi;

CREATE VIEW bi.attempts WITH (security_invoker = true) AS SELECT * FROM attempts;
CREATE VIEW bi.changes WITH (security_invoker = true) AS SELECT * FROM changes;
CREATE VIEW bi.phases WITH (security_invoker = true) AS SELECT * FROM phases;
CREATE VIEW bi.checks WITH (security_invoker = true) AS SELECT * FROM checks;
CREATE VIEW bi.usage WITH (security_invoker = true) AS SELECT * FROM usage;
CREATE VIEW bi.points WITH (security_invoker = true) AS SELECT * FROM points;
CREATE VIEW bi.projects WITH (security_invoker = true) AS
    SELECT project_id, name FROM dim_project;
CREATE VIEW bi.repositories WITH (security_invoker = true) AS
    SELECT repository_id, project_id, name FROM dim_repository;
CREATE VIEW bi.agents WITH (security_invoker = true) AS
    SELECT agent_id, project_id, name, harness, model, disabled_at FROM dim_agent;

-- The views read as their reader, so it needs the objects beneath them;
-- row-level security limits each.
GRANT USAGE ON SCHEMA bi, public TO magentos_analytics_bi;
GRANT SELECT ON ALL TABLES IN SCHEMA bi TO magentos_analytics_bi;
GRANT SELECT ON attempts, changes, phases, checks, usage, points, fact_attempt, fact_change,
                fact_phase, fact_check_run, fact_usage, fact_point, dim_project,
                dim_repository, dim_task, dim_agent_version, dim_agent, prices
    TO magentos_analytics_bi;
