-- Users are now accounts of the identity service. The control plane keeps a
-- read-only copy, fed by its `io.magentos.account.*` events, and records
-- which events it applied so a redelivery changes nothing.

-- Display names need not be unique; emails are, as in the identity service.
ALTER TABLE users DROP CONSTRAINT users_name_key;
ALTER TABLE users
    ADD COLUMN email TEXT UNIQUE CHECK (email IS NULL OR email = lower(email)),
    ADD COLUMN disabled_at TIMESTAMPTZ;

-- Events of other services already applied, by their CloudEvents source and id.
CREATE TABLE consumed_events (
    source TEXT NOT NULL,
    event_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    consumed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source, event_id)
);
