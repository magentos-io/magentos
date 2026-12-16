-- Access: grants of capabilities, agents' requests for them, and the setting
-- that lets agents ask (see `magentos_domain::access`).
--
-- `scope_id` has no foreign key because it points at one of three tables; the
-- storage code checks that the scope exists. A grant to an agent always ends.
-- No column is secret.
CREATE TABLE access_grants (
    id UUID PRIMARY KEY,
    subject_kind TEXT NOT NULL CONSTRAINT access_grants_subject_kind_check
        CHECK (subject_kind IN ('user', 'agent')),
    subject_id UUID NOT NULL,
    capability TEXT NOT NULL CONSTRAINT access_grants_capability_check
        CHECK (capability LIKE 'io.magentos.%'),
    params JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT access_grants_params_check CHECK (jsonb_typeof(params) = 'object'),
    scope TEXT NOT NULL CONSTRAINT access_grants_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID,
    expires_at TIMESTAMPTZ,
    granted_by UUID,
    request_id UUID,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ,
    revoked_by UUID,
    CONSTRAINT access_grants_scope_id_check CHECK ((scope = 'deployment') = (scope_id IS NULL)),
    CONSTRAINT access_grants_agent_ends_check CHECK (subject_kind <> 'agent' OR expires_at IS NOT NULL)
);

CREATE INDEX access_grants_subject_idx ON access_grants (subject_kind, subject_id)
    WHERE revoked_at IS NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON access_grants
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'subject_id,scope_id');

CREATE TABLE access_requests (
    id UUID PRIMARY KEY,
    agent_id UUID NOT NULL,
    capability TEXT NOT NULL CONSTRAINT access_requests_capability_check
        CHECK (capability LIKE 'io.magentos.%'),
    params JSONB NOT NULL DEFAULT '{}'
        CONSTRAINT access_requests_params_check CHECK (jsonb_typeof(params) = 'object'),
    scope TEXT NOT NULL CONSTRAINT access_requests_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID,
    reason TEXT NOT NULL,
    task_id UUID,
    status TEXT NOT NULL DEFAULT 'pending' CONSTRAINT access_requests_status_check
        CHECK (status IN ('pending', 'approved', 'denied', 'expired')),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    answered_by UUID,
    answered_at TIMESTAMPTZ,
    grant_id UUID,
    CONSTRAINT access_requests_scope_id_check CHECK ((scope = 'deployment') = (scope_id IS NULL))
);

CREATE INDEX access_requests_pending_idx ON access_requests (agent_id) WHERE status = 'pending';

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON access_requests
    FOR EACH ROW EXECUTE FUNCTION record_change('id', 'agent_id,scope_id,task_id');

-- Whether agents may ask for capabilities at a scope. The widest scope that
-- sets it decides, and a narrower one can only turn it off.
CREATE TABLE delegation_settings (
    scope TEXT NOT NULL CONSTRAINT delegation_settings_scope_check
        CHECK (scope IN ('deployment', 'organization', 'project', 'repository')),
    scope_id UUID,
    enabled BOOLEAN NOT NULL,
    changed_by UUID,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT delegation_settings_scope_id_check CHECK ((scope = 'deployment') = (scope_id IS NULL))
);

CREATE UNIQUE INDEX delegation_settings_scope_idx
    ON delegation_settings (scope, COALESCE(scope_id, '00000000-0000-0000-0000-000000000000'::uuid));

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON delegation_settings
    FOR EACH ROW EXECUTE FUNCTION record_change('scope,scope_id', 'scope_id');
