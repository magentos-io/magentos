-- Provider kinds are resolved through the application registry (GitHub, GitLab,
-- Jira, generic Git, and future adapters). The fixed provider list in 0004 made
-- the database reject every kind except the three original ones, so replace it
-- with a format check that matches `ConnectionProvider` validation.
ALTER TABLE connections
    DROP CONSTRAINT IF EXISTS connections_provider_check;

ALTER TABLE connections
    ADD CONSTRAINT connections_provider_format_check
        CHECK (provider ~ '^[a-z0-9_]{1,63}$');
