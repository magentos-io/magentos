-- When the holder last claimed or renewed the lease, in database time.
--
-- With `expires_at` it gives the duration granted at that call, so a console
-- can tell an agent that missed its renewal (past the last third of the
-- grant, as `renew_before` tells agents) from one still inside its rhythm,
-- without reading each task's history. Leases written before the column
-- existed keep it empty. The existing `record_change` trigger on `leases`
-- already covers the column, and it is not secret.
ALTER TABLE leases
    ADD COLUMN renewed_at TIMESTAMPTZ;
