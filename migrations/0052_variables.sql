-- Variables: environment values that are not secret, so they live here with
-- their value and may be read by whoever manages the scope. They follow the
-- same scopes, environments, and names as secrets (0051).
--
-- A text column cannot hold a NUL byte, so the contract's value rule needs no
-- check here.
--
-- `exposure` says whether the checks only, or the harness too, receive it. No
-- column is secret.
CREATE TABLE variables (
    id UUID PRIMARY KEY,
    organization_id UUID REFERENCES organizations(id),
    user_id UUID REFERENCES users(id),
    project_id UUID REFERENCES projects(id),
    repository_id UUID REFERENCES repositories(id),
    environment TEXT
        CONSTRAINT variables_environment_check
        CHECK (environment IS NULL OR environment ~ '^[a-z][a-z0-9-]{0,62}$'),
    name TEXT NOT NULL
        CONSTRAINT variables_name_check CHECK (name ~ '^[A-Z_][A-Z0-9_]{0,127}$'),
    value TEXT NOT NULL
        CONSTRAINT variables_value_check
        CHECK (octet_length(value) <= 65536),
    exposure TEXT NOT NULL DEFAULT 'harness'
        CONSTRAINT variables_exposure_check CHECK (exposure IN ('checks', 'harness')),
    version BIGINT NOT NULL DEFAULT 1
        CONSTRAINT variables_version_check CHECK (version > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT variables_exactly_one_scope_check
        CHECK (num_nonnulls(organization_id, user_id, project_id, repository_id) = 1)
);

CREATE UNIQUE INDEX variables_organization_name_idx
    ON variables (organization_id, COALESCE(environment, ''), name) WHERE organization_id IS NOT NULL;
CREATE UNIQUE INDEX variables_user_name_idx
    ON variables (user_id, COALESCE(environment, ''), name) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX variables_project_name_idx
    ON variables (project_id, COALESCE(environment, ''), name) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX variables_repository_name_idx
    ON variables (repository_id, COALESCE(environment, ''), name) WHERE repository_id IS NOT NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON variables
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,organization_id,user_id,project_id,repository_id');
