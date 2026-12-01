-- Service keys: credentials of background services, such as the worker's
-- placement planner, which the identity service exchanges for access tokens
-- of kind `service` carrying the key's scopes. Only the prefix, the lookup
-- key, and a SHA-256 of the whole key (`mags_<prefix>_<secret>`) are stored;
-- `key_hash` is secret and stays out of the change log.
CREATE TABLE service_keys (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (btrim(name) <> '' AND char_length(name) <= 100),
    scopes TEXT[] NOT NULL CHECK (cardinality(scopes) > 0),
    prefix TEXT NOT NULL UNIQUE CHECK (prefix ~ '^[0-9A-Za-z]{8}$'),
    key_hash TEXT NOT NULL CHECK (key_hash ~ '^[0-9a-f]{64}$'),
    created_by TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON service_keys
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'key_hash');
