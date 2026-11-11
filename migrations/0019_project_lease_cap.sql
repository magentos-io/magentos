-- The longest lease an agent of the project may hold at once, in seconds.
--
-- It used to be one constant for every project. A model that spends minutes on
-- one generation can only call a tool between turns, so it needs a longer lease
-- than a hosted agent; the default stays 300 so no existing project changes.
-- Claim and renew read it inside their own transaction and clamp the requested
-- duration to it. The existing `record_change` trigger on `projects` already
-- covers the column, and it is not secret.
ALTER TABLE projects
    ADD COLUMN max_lease_seconds INTEGER NOT NULL DEFAULT 300
        CONSTRAINT projects_max_lease_seconds_check
        CHECK (max_lease_seconds BETWEEN 60 AND 1800);
