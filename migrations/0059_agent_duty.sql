-- An agent's duty: what it does in a flow (see `magentos_contracts::duties`).
-- The duty matrix, a versioned document, says which kinds of task and which
-- capabilities each duty has; the column only names the duty. Agents that
-- existed take the default, `developer`, which keeps what they could do.
ALTER TABLE agents ADD COLUMN duty TEXT NOT NULL DEFAULT 'developer'
    CONSTRAINT agents_duty_check CHECK (duty ~ '^[a-z0-9][a-z0-9._-]{0,63}$');
