-- How and when each task lease ended, so that a lease that simply lapsed is
-- recorded once as `io.magentos.task.lease_expired.v1`.
--
-- A release, the end of the lease's change, or an operator's requeue ends a
-- lease explicitly. A lease whose holder stopped renewing ends only by lapsing,
-- which nothing wrote down: the claim that takes the task over, or the worker's
-- sweep, now records it, and `ended_at` makes sure only one of them does.
-- A new claim of the same row starts a new lease and clears both columns.
--
-- Leases that had already lapsed before this migration are marked
-- `unrecorded`, so deploying it does not emit a burst of old lapses. Neither
-- column is secret; the existing `record_change` trigger covers them.
ALTER TABLE leases
    ADD COLUMN ended_at TIMESTAMPTZ,
    ADD COLUMN ending TEXT
        CONSTRAINT leases_ending_check
        CHECK (ending IN ('released', 'change_ended', 'requeued', 'expired', 'unrecorded')),
    ADD CONSTRAINT leases_ended_check CHECK ((ended_at IS NULL) = (ending IS NULL));

UPDATE leases SET ended_at = expires_at, ending = 'unrecorded' WHERE expires_at <= now();

-- The sweep looks for lapsed leases nobody recorded yet.
CREATE INDEX leases_unended_expiry ON leases (expires_at)
    WHERE ended_at IS NULL;
