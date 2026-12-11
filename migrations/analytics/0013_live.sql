-- What is going on now (docs/ANALYTICS.md, "Live"): lease renewals, the
-- phase each attempt is in, and views of what runs, waits, and works now.
-- Derived data, without the `record_change` trigger (see 0001).

-- The last renewal of each attempt's lease, kept apart from `fact_attempt`
-- so a renewal marks no rolled-up hour dirty. The `attempts` projection
-- writes it; an older renewal never replaces a newer one.
CREATE TABLE fact_attempt_renewal (
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    renewed_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (task_id, lease_epoch)
);

-- The phase a runner last said it started, per attempt (reported). The
-- `reports` projection writes it; an older start never replaces a newer one.
CREATE TABLE fact_phase_started (
    task_id UUID NOT NULL,
    lease_epoch BIGINT NOT NULL,
    agent_id UUID NOT NULL,
    phase TEXT NOT NULL CHECK (phase IN ('clone', 'prepare', 'harness', 'checks', 'push')),
    started_at TIMESTAMPTZ NOT NULL,
    trust TEXT NOT NULL DEFAULT 'reported' CHECK (trust IN ('observed', 'reported')),
    PRIMARY KEY (task_id, lease_epoch)
);

-- Visible where their attempt is (see 0003 and 0005).
ALTER TABLE fact_attempt_renewal ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_attempt_renewal USING (
    EXISTS (SELECT 1 FROM fact_attempt attempt
            WHERE attempt.task_id = fact_attempt_renewal.task_id
              AND attempt.lease_epoch = fact_attempt_renewal.lease_epoch)
);
ALTER TABLE fact_phase_started ENABLE ROW LEVEL SECURITY;
CREATE POLICY scoped ON fact_phase_started USING (
    EXISTS (SELECT 1 FROM fact_attempt attempt
            WHERE attempt.task_id = fact_phase_started.task_id
              AND attempt.lease_epoch = fact_phase_started.lease_epoch)
);

-- Attempts claimed and not ended, with their last renewal, their phase, and
-- the tokens and cost reported so far.
CREATE VIEW running WITH (security_invoker = true) AS
SELECT attempt.task_id, attempt.lease_epoch, attempt.project_id, attempt.repository_id,
       attempt.agent_id, attempt.harness, attempt.model, attempt.attempt,
       attempt.claimed_at, renewal.renewed_at AS last_renewed_at,
       started.phase, started.started_at AS phase_started_at,
       COALESCE(spent.input_tokens, 0)::bigint AS input_tokens,
       COALESCE(spent.output_tokens, 0)::bigint AS output_tokens,
       spent.cost_usd
FROM attempts attempt
LEFT JOIN fact_attempt_renewal renewal
       ON renewal.task_id = attempt.task_id AND renewal.lease_epoch = attempt.lease_epoch
LEFT JOIN fact_phase_started started
       ON started.task_id = attempt.task_id AND started.lease_epoch = attempt.lease_epoch
LEFT JOIN LATERAL (
    SELECT sum(usage.input_tokens + usage.cache_read_tokens) AS input_tokens,
           sum(usage.output_tokens) AS output_tokens,
           sum(usage.cost_usd) AS cost_usd
    FROM usage
    WHERE usage.task_id = attempt.task_id AND usage.lease_epoch = attempt.lease_epoch
) spent ON TRUE
WHERE attempt.claimed_at IS NOT NULL AND attempt.ended_at IS NULL;

-- Tasks waiting for a claim now. `waiting` reads with the owner's rights,
-- so the scope is checked here, as row-level security would.
CREATE VIEW waiting_now AS
SELECT task_id, repository_id, project_id, since
FROM waiting
WHERE until IS NULL AND analytics_visible(project_id);

-- Each runner host's slots as its last report left them. A host reports
-- only when its availability changes, so a quiet host's last report still
-- holds; a busy slot past its reservation is `stale`.
CREATE VIEW slots_now WITH (security_invoker = true) AS
SELECT slot.host_id, slot.agent_id, slot.project_id, slot.at, slot.task_id,
       CASE WHEN slot.state = 'busy' AND slot.busy_until < now() THEN 'stale'
            ELSE slot.state END AS state
FROM fact_availability slot
JOIN (SELECT DISTINCT ON (host_id) host_id, sequence
      FROM fact_availability
      ORDER BY host_id, sequence DESC) latest
  ON latest.host_id = slot.host_id AND latest.sequence = slot.sequence;

GRANT SELECT ON fact_attempt_renewal, fact_phase_started, running, waiting_now, slots_now
    TO magentos_analytics_reader;

CREATE VIEW bi.running WITH (security_invoker = true) AS SELECT * FROM running;
GRANT SELECT ON bi.running TO magentos_analytics_bi;
GRANT SELECT ON fact_attempt_renewal, fact_phase_started, running TO magentos_analytics_bi;

-- Wakes the live streams of every replica once an applied event commits
-- (see `crate::live`). The payload is empty: streams read what changed.
CREATE FUNCTION notify_live() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('magentos_analytics_live', '');
    RETURN NULL;
END;
$$;

CREATE TRIGGER notify_live AFTER INSERT ON raw_events
    FOR EACH STATEMENT EXECUTE FUNCTION notify_live();
-- Only when a rule starts or stops firing: an evaluation that changes
-- nothing else must not wake the streams, nor the evaluation they trigger.
CREATE TRIGGER notify_live AFTER UPDATE ON alert_states
    FOR EACH ROW WHEN (OLD.firing IS DISTINCT FROM NEW.firing)
    EXECUTE FUNCTION notify_live();
CREATE TRIGGER notify_live_removed AFTER DELETE ON alert_states
    FOR EACH STATEMENT EXECUTE FUNCTION notify_live();

-- The last minutes' endings, which a snapshot counts.
CREATE INDEX fact_attempt_ended_idx ON fact_attempt (ended_at);
