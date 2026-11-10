-- Delivery of outbox rows to the worker.
--
-- A worker claims a due row in a short transaction of its own: it raises
-- `attempts`, sets `claimed_until` to the end of its visibility timeout, and
-- moves `next_attempt_at` there too, so that the row becomes due again only if
-- the claim lapses. It commits and does the work outside any transaction.
--
-- A worker settles a row (delivered, retried, or dead-lettered) only while
-- `claimed_until` is in the future and `attempts` still equals the value its
-- claim returned. Every settlement clears `claimed_until`. A worker whose
-- claim lapsed, was taken over, or was already settled can therefore never
-- settle the row again.
--
-- `published_at` marks a delivered row for every destination, not only the
-- event bus. A dead-lettered row is never claimed again. The outbox stays out
-- of the change log: claims would otherwise flood it.
ALTER TABLE outbox
    ADD COLUMN claimed_until TIMESTAMPTZ,
    ADD COLUMN last_error TEXT,
    ADD COLUMN dead_lettered_at TIMESTAMPTZ;

DROP INDEX outbox_unpublished_idx;
CREATE INDEX outbox_pending_idx ON outbox (destination, next_attempt_at)
    WHERE published_at IS NULL AND dead_lettered_at IS NULL;
