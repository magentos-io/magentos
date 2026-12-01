-- Rollups and the queue (docs/ANALYTICS.md, "Rollups"). Everything here is
-- derived data, without the `record_change` trigger (see 0001).
--
-- An hourly rollup holds, per hour and per combination of dimensions, how
-- many facts there were and the sum, count, least, and greatest of each
-- measure: counts, sums, averages, extremes, and ratios add up from it
-- exactly, at any coarser grain. Percentiles do not, and keep reading facts.
--
-- A fact that changes marks its hours dirty, through the triggers below. The
-- service recomputes dirty hours in the background, and meanwhile a query
-- reads the facts of the dirty hours and the rollup of the others in one
-- statement, so an answer is never staler for being rolled up.

-- What the queue needs to know that the facts did not say yet.
ALTER TABLE fact_attempt ADD COLUMN requeued BOOLEAN NOT NULL DEFAULT FALSE;
COMMENT ON COLUMN fact_attempt.requeued IS
    'The change of this attempt ended and its task went back to the queue.';
ALTER TABLE dim_task ADD COLUMN deleted_at TIMESTAMPTZ;

-- An operator put a task back in the queue, without an attempt ending.
CREATE TABLE fact_task_requeue (
    task_id UUID NOT NULL,
    requeued_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (task_id, requeued_at)
);

-- Each stretch of time a task waited for a claim: from its creation, the
-- release or lapse of an attempt, or a requeue, to its next claim or its
-- deletion. Blocked tasks wait too.
CREATE VIEW waiting AS
WITH starts AS (
    SELECT task_id, created_at AS since FROM dim_task WHERE created_at IS NOT NULL
    UNION ALL
    SELECT task_id, ended_at FROM fact_attempt
    WHERE ended_at IS NOT NULL AND (outcome IN ('released', 'expired') OR requeued)
    UNION ALL
    SELECT task_id, requeued_at FROM fact_task_requeue
)
SELECT start.task_id, task.repository_id, repository.project_id, start.since,
       -- LEAST ignores a NULL: a task never claimed nor deleted still waits.
       LEAST(
           (SELECT min(attempt.claimed_at) FROM fact_attempt attempt
            WHERE attempt.task_id = start.task_id AND attempt.claimed_at >= start.since),
           task.deleted_at
       ) AS until
FROM starts start
JOIN dim_task task ON task.task_id = start.task_id
JOIN dim_repository repository ON repository.repository_id = task.repository_id;

-- Hours to recompute, per source: `attempts`, `changes`, or `queue`.
CREATE TABLE rollup_dirty (
    source TEXT NOT NULL,
    bucket TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (source, bucket)
);

-- How far the queue's hourly series is computed.
CREATE TABLE rollup_progress (
    source TEXT PRIMARY KEY,
    filled_until TIMESTAMPTZ
);

-- TG_ARGV[0]: the source whose hours to mark; the others: the time columns
-- whose hours, before and after the change, are dirty.
CREATE FUNCTION mark_rollup_dirty() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    position INTEGER;
    stamp TEXT;
BEGIN
    FOR position IN 1 .. TG_NARGS - 1 LOOP
        IF TG_OP <> 'INSERT' THEN
            stamp := to_jsonb(OLD) ->> TG_ARGV[position];
            IF stamp IS NOT NULL THEN
                INSERT INTO rollup_dirty (source, bucket)
                VALUES (TG_ARGV[0], date_trunc('hour', stamp::timestamptz, 'UTC'))
                ON CONFLICT DO NOTHING;
            END IF;
        END IF;
        IF TG_OP <> 'DELETE' THEN
            stamp := to_jsonb(NEW) ->> TG_ARGV[position];
            IF stamp IS NOT NULL THEN
                INSERT INTO rollup_dirty (source, bucket)
                VALUES (TG_ARGV[0], date_trunc('hour', stamp::timestamptz, 'UTC'))
                ON CONFLICT DO NOTHING;
            END IF;
        END IF;
    END LOOP;
    RETURN NULL;
END;
$$;

CREATE TRIGGER rollup_attempts AFTER INSERT OR UPDATE OR DELETE ON fact_attempt
    FOR EACH ROW EXECUTE FUNCTION mark_rollup_dirty('attempts', 'claimed_at', 'ended_at');
CREATE TRIGGER rollup_queue AFTER INSERT OR UPDATE OR DELETE ON fact_attempt
    FOR EACH ROW EXECUTE FUNCTION mark_rollup_dirty('queue', 'claimed_at', 'ended_at');
CREATE TRIGGER rollup_changes AFTER INSERT OR UPDATE OR DELETE ON fact_change
    FOR EACH ROW EXECUTE FUNCTION mark_rollup_dirty('changes', 'proposed_at', 'ended_at');
CREATE TRIGGER rollup_queue AFTER INSERT OR UPDATE OR DELETE ON dim_task
    FOR EACH ROW EXECUTE FUNCTION mark_rollup_dirty('queue', 'created_at', 'deleted_at');
CREATE TRIGGER rollup_queue AFTER INSERT OR UPDATE OR DELETE ON fact_task_requeue
    FOR EACH ROW EXECUTE FUNCTION mark_rollup_dirty('queue', 'requeued_at');

-- One row per time column, hour, and combination of the source's dimensions.
CREATE TABLE rollup_attempts_hour (
    time_column TEXT NOT NULL,
    bucket TIMESTAMPTZ NOT NULL,
    project_id UUID,
    repository_id UUID,
    agent_id UUID,
    harness TEXT,
    model TEXT,
    outcome TEXT,
    trust TEXT,
    facts BIGINT NOT NULL,
    duration_seconds_sum FLOAT8,
    duration_seconds_count BIGINT NOT NULL,
    duration_seconds_min FLOAT8,
    duration_seconds_max FLOAT8,
    time_to_claim_seconds_sum FLOAT8,
    time_to_claim_seconds_count BIGINT NOT NULL,
    time_to_claim_seconds_min FLOAT8,
    time_to_claim_seconds_max FLOAT8
);

CREATE INDEX rollup_attempts_hour_idx ON rollup_attempts_hour (time_column, bucket);

CREATE TABLE rollup_changes_hour (
    time_column TEXT NOT NULL,
    bucket TIMESTAMPTZ NOT NULL,
    project_id UUID,
    repository_id UUID,
    agent_id UUID,
    harness TEXT,
    model TEXT,
    status TEXT,
    trust TEXT,
    facts BIGINT NOT NULL,
    integration_seconds_sum FLOAT8,
    integration_seconds_count BIGINT NOT NULL,
    integration_seconds_min FLOAT8,
    integration_seconds_max FLOAT8,
    lead_seconds_sum FLOAT8,
    lead_seconds_count BIGINT NOT NULL,
    lead_seconds_min FLOAT8,
    lead_seconds_max FLOAT8
);

CREATE INDEX rollup_changes_hour_idx ON rollup_changes_hour (time_column, bucket);

-- Tasks waiting at the end of each hour, per repository; zero rows included,
-- so a quiet hour reads as an empty queue rather than as no answer.
CREATE TABLE rollup_queue_hour (
    bucket TIMESTAMPTZ NOT NULL,
    project_id UUID NOT NULL,
    repository_id UUID NOT NULL,
    waiting BIGINT NOT NULL,
    PRIMARY KEY (bucket, repository_id)
);

-- Facts recorded before this migration are rolled up by the first refresh.
INSERT INTO rollup_dirty (source, bucket)
SELECT 'attempts', date_trunc('hour', at, 'UTC')
FROM fact_attempt, LATERAL (VALUES (claimed_at), (ended_at)) AS times (at)
WHERE at IS NOT NULL
UNION
SELECT 'changes', date_trunc('hour', at, 'UTC')
FROM fact_change, LATERAL (VALUES (proposed_at), (ended_at)) AS times (at)
WHERE at IS NOT NULL
ON CONFLICT DO NOTHING;

-- Queries read rollups under the same guard as facts (see 0003), and the
-- dirty hours to know which hours to read from facts instead.
ALTER TABLE rollup_attempts_hour ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON rollup_attempts_hour USING (analytics_visible(project_id));
ALTER TABLE rollup_changes_hour ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON rollup_changes_hour USING (analytics_visible(project_id));
ALTER TABLE rollup_queue_hour ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON rollup_queue_hour USING (analytics_visible(project_id));

GRANT SELECT ON rollup_attempts_hour, rollup_changes_hour, rollup_queue_hour, rollup_dirty
    TO magentos_analytics_reader;
