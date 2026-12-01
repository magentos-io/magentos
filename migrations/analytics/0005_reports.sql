-- What runners report about their attempts (docs/ANALYTICS.md, "Reports
-- from runners"): phases, check runs, and model token usage. Derived data,
-- without the `record_change` trigger (see 0001).
--
-- Every row is `reported`: an agent's runner said so, and the control plane
-- did not witness it. Reports are for display and cost; no decision rests
-- on them (docs/adr/0004). The ingest route accepted each only within the
-- lease of an attempt of the agent that sent it.
--
-- A report is keyed by its sender and the id the sender gave it. Project,
-- repository, and harness come from the attempt, through the views, so a
-- report recorded before a dimension changes reads like any other.

CREATE TABLE fact_phase (
    agent_id UUID NOT NULL,
    event_id UUID NOT NULL,
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    phase TEXT NOT NULL CHECK (phase IN ('clone', 'prepare', 'harness', 'checks', 'push')),
    started_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ NOT NULL,
    succeeded BOOLEAN NOT NULL,
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (agent_id, event_id)
);

CREATE INDEX fact_phase_attempt_idx ON fact_phase (task_id, lease_epoch);
CREATE INDEX fact_phase_ended_idx ON fact_phase (ended_at);

CREATE TABLE fact_check_run (
    agent_id UUID NOT NULL,
    event_id UUID NOT NULL,
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    name TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL,
    ended_at TIMESTAMPTZ NOT NULL,
    passed BOOLEAN NOT NULL,
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (agent_id, event_id)
);

CREATE INDEX fact_check_run_attempt_idx ON fact_check_run (task_id, lease_epoch);
CREATE INDEX fact_check_run_ended_idx ON fact_check_run (ended_at);

CREATE TABLE fact_usage (
    agent_id UUID NOT NULL,
    event_id UUID NOT NULL,
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    model TEXT NOT NULL,
    input_tokens BIGINT NOT NULL CHECK (input_tokens >= 0),
    output_tokens BIGINT NOT NULL CHECK (output_tokens >= 0),
    cache_read_tokens BIGINT NOT NULL CHECK (cache_read_tokens >= 0),
    cache_write_tokens BIGINT NOT NULL CHECK (cache_write_tokens >= 0),
    at TIMESTAMPTZ NOT NULL,
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (agent_id, event_id)
);

CREATE INDEX fact_usage_attempt_idx ON fact_usage (task_id, lease_epoch);
CREATE INDEX fact_usage_at_idx ON fact_usage (at);

-- A report is visible where its attempt is (see 0003): the attempt's own
-- policy applies inside these.
ALTER TABLE fact_phase ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_phase USING (
    EXISTS (SELECT 1 FROM fact_attempt attempt
            WHERE attempt.task_id = fact_phase.task_id
              AND attempt.lease_epoch = fact_phase.lease_epoch)
);
ALTER TABLE fact_check_run ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_check_run USING (
    EXISTS (SELECT 1 FROM fact_attempt attempt
            WHERE attempt.task_id = fact_check_run.task_id
              AND attempt.lease_epoch = fact_check_run.lease_epoch)
);
ALTER TABLE fact_usage ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_usage USING (
    EXISTS (SELECT 1 FROM fact_attempt attempt
            WHERE attempt.task_id = fact_usage.task_id
              AND attempt.lease_epoch = fact_usage.lease_epoch)
);

CREATE VIEW phases WITH (security_invoker = true) AS
SELECT phase.task_id, phase.lease_epoch, attempt.project_id, attempt.repository_id,
       phase.agent_id, attempt.harness, attempt.model, phase.phase,
       CASE WHEN phase.succeeded THEN 'succeeded' ELSE 'failed' END AS outcome,
       phase.started_at, phase.ended_at, phase.trust,
       EXTRACT(EPOCH FROM phase.ended_at - phase.started_at)::float8 AS duration_seconds
FROM fact_phase phase
JOIN attempts attempt
  ON attempt.task_id = phase.task_id AND attempt.lease_epoch = phase.lease_epoch;

CREATE VIEW checks WITH (security_invoker = true) AS
SELECT check_run.task_id, check_run.lease_epoch, attempt.project_id,
       attempt.repository_id, check_run.agent_id, attempt.harness, attempt.model,
       check_run.name,
       CASE WHEN check_run.passed THEN 'passed' ELSE 'failed' END AS outcome,
       check_run.started_at, check_run.ended_at,
       check_run.trust,
       EXTRACT(EPOCH FROM check_run.ended_at - check_run.started_at)::float8 AS duration_seconds
FROM fact_check_run check_run
JOIN attempts attempt
  ON attempt.task_id = check_run.task_id AND attempt.lease_epoch = check_run.lease_epoch;

-- The model is the one the harness reported using, which may differ from
-- the one the agent declares.
CREATE VIEW usage WITH (security_invoker = true) AS
SELECT usage.task_id, usage.lease_epoch, attempt.project_id, attempt.repository_id,
       usage.agent_id, attempt.harness, usage.model, usage.at, usage.trust,
       usage.input_tokens::float8 AS input_tokens,
       usage.output_tokens::float8 AS output_tokens,
       usage.cache_read_tokens::float8 AS cache_read_tokens,
       usage.cache_write_tokens::float8 AS cache_write_tokens,
       (usage.input_tokens + usage.output_tokens + usage.cache_read_tokens
        + usage.cache_write_tokens)::float8 AS total_tokens
FROM fact_usage usage
JOIN attempts attempt
  ON attempt.task_id = usage.task_id AND attempt.lease_epoch = usage.lease_epoch;

GRANT SELECT ON fact_phase, fact_check_run, fact_usage, phases, checks, usage
    TO magentos_analytics_reader;
