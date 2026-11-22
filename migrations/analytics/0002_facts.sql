-- The first facts and dimensions (docs/ANALYTICS.md, "Facts"). All of them
-- are derived data: projections write them from events, a rebuild deletes and
-- replays them, and they have no `record_change` trigger (see 0001).
--
-- Events arrive in no guaranteed order, so every row records the event time
-- of what it holds, and an update applies only when it is newer (or, for the
-- end of an attempt, older: the first ending counts). Replaying the same
-- events in any order gives the same rows.

-- Where an ordered projection stands in each aggregate's history: the last
-- `sequence` it applied. Its later events wait in `raw_events` until the gap
-- is filled.
CREATE TABLE projection_positions (
    projection TEXT NOT NULL,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    sequence BIGINT NOT NULL,
    PRIMARY KEY (projection, aggregate_type, aggregate_id)
);

-- Dimensions: what facts are cut by. Names are kept; titles, descriptions,
-- URLs, and anything else a person wrote are not.
CREATE TABLE dim_project (
    project_id UUID PRIMARY KEY,
    name TEXT,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE dim_repository (
    repository_id UUID PRIMARY KEY,
    project_id UUID,
    name TEXT,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE dim_task (
    task_id UUID PRIMARY KEY,
    repository_id UUID,
    priority INTEGER,
    created_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL
);

-- An agent's profile over time: one row per version, so a fact can be cut by
-- the harness and model in force when it happened.
CREATE TABLE dim_agent_version (
    agent_id UUID NOT NULL,
    valid_from TIMESTAMPTZ NOT NULL,
    project_id UUID NOT NULL,
    -- Cleared when the agent is erased.
    name TEXT,
    harness TEXT,
    model TEXT,
    disabled_at TIMESTAMPTZ,
    PRIMARY KEY (agent_id, valid_from)
);

CREATE VIEW dim_agent_history AS
SELECT agent_id, valid_from,
       lead(valid_from) OVER (PARTITION BY agent_id ORDER BY valid_from) AS valid_to,
       project_id, name, harness, model, disabled_at
FROM dim_agent_version;

CREATE VIEW dim_agent AS
SELECT DISTINCT ON (agent_id) agent_id, project_id, name, harness, model, disabled_at
FROM dim_agent_version
ORDER BY agent_id, valid_from DESC;

-- One row per attempt: a lease, from its claim to its first ending.
CREATE TABLE fact_attempt (
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    project_id UUID,
    repository_id UUID,
    agent_id UUID,
    harness TEXT,
    model TEXT,
    attempt INTEGER,
    claimed_at TIMESTAMPTZ,
    proposed_at TIMESTAMPTZ,
    change_id UUID,
    -- When the attempt ended: the release, the lapse, or the end of its change.
    ended_at TIMESTAMPTZ,
    outcome TEXT CHECK (outcome IN ('released', 'expired', 'integrated', 'not_integrated')),
    -- Event time of the ending recorded, so that the first one counts.
    outcome_event_at TIMESTAMPTZ,
    -- Every fact here is witnessed by the control plane.
    trust TEXT NOT NULL DEFAULT 'observed' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (task_id, lease_epoch)
);

CREATE INDEX fact_attempt_claimed_idx ON fact_attempt (claimed_at);
CREATE INDEX fact_attempt_project_idx ON fact_attempt (project_id, claimed_at);

-- One row per proposed change, with when it reached each status.
CREATE TABLE fact_change (
    change_id UUID PRIMARY KEY,
    task_id UUID,
    agent_id UUID,
    lease_epoch BIGINT,
    harness TEXT,
    model TEXT,
    proposed_at TIMESTAMPTZ,
    validating_at TIMESTAMPTZ,
    validated_at TIMESTAMPTZ,
    approved_at TIMESTAMPTZ,
    ended_at TIMESTAMPTZ,
    status TEXT,
    status_at TIMESTAMPTZ,
    trust TEXT NOT NULL DEFAULT 'observed' CHECK (trust IN ('observed', 'reported'))
);

CREATE INDEX fact_change_proposed_idx ON fact_change (proposed_at);

-- Facts with every dimension resolved: what the semantic layer reads. A fact
-- recorded before its event carried the project or repository takes them
-- from the dimensions.
CREATE VIEW attempts AS
SELECT attempt.task_id, attempt.lease_epoch,
       COALESCE(attempt.repository_id, task.repository_id) AS repository_id,
       COALESCE(attempt.project_id, repository.project_id) AS project_id,
       attempt.agent_id, attempt.harness, attempt.model, attempt.attempt,
       attempt.claimed_at, attempt.proposed_at, attempt.change_id,
       attempt.ended_at, attempt.outcome, attempt.trust,
       EXTRACT(EPOCH FROM attempt.ended_at - attempt.claimed_at)::float8 AS duration_seconds
FROM fact_attempt attempt
LEFT JOIN dim_task task ON task.task_id = attempt.task_id
LEFT JOIN dim_repository repository
       ON repository.repository_id = COALESCE(attempt.repository_id, task.repository_id);

CREATE VIEW changes AS
SELECT change.change_id, change.task_id, task.repository_id, repository.project_id,
       change.agent_id, change.harness, change.model, change.lease_epoch,
       change.proposed_at, change.validated_at, change.approved_at, change.ended_at,
       change.status, change.trust,
       EXTRACT(EPOCH FROM change.ended_at - change.proposed_at)::float8 AS integration_seconds
FROM fact_change change
LEFT JOIN dim_task task ON task.task_id = change.task_id
LEFT JOIN dim_repository repository ON repository.repository_id = task.repository_id;

-- Deletions already erased, by the id of their event, so that replaying the
-- history in a rebuild never erases twice.
CREATE TABLE erasures (
    event_id TEXT PRIMARY KEY,
    erased_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
