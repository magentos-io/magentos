-- Kits: each scope's settings for the language packs, versioned like
-- `verification_settings` (see `magentos_domain::run_profile`).
--
-- The deployment's `scope_id` is the nil UUID. `scope_id` has no foreign key
-- because it points at one of three tables; the storage code checks that the
-- scope exists. No column is secret.
CREATE TABLE kit_settings (
    scope TEXT NOT NULL CONSTRAINT kit_settings_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID NOT NULL,
    version INTEGER NOT NULL CONSTRAINT kit_settings_version_check CHECK (version > 0),
    settings JSONB NOT NULL
        CONSTRAINT kit_settings_settings_check CHECK (jsonb_typeof(settings) = 'object'),
    defined_by UUID,
    defined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (scope, scope_id, version),
    CONSTRAINT kit_settings_deployment_check
        CHECK ((scope = 'deployment') = (scope_id = '00000000-0000-0000-0000-000000000000'::uuid))
);

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON kit_settings
    FOR EACH ROW EXECUTE FUNCTION record_change('scope,scope_id,version', 'scope_id');
