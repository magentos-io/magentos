ALTER TABLE connections
    DROP CONSTRAINT connections_provider_auth_check;

ALTER TABLE connections
    ADD COLUMN provider_config JSONB NOT NULL DEFAULT '{}'::JSONB;
