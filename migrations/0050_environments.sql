-- Environments: named sets of variables and secrets (`test`, `staging`) that an
-- organisation, a user, a project, or a repository defines (ADR 0013).
--
-- A row holds what the name means at one scope: how far agents may use it and
-- its revision, which every change to its contents raises. The same name at
-- several scopes is one environment seen through layers. Variables and secrets
-- name their environment as text, and a scope's base layer has none. No column
-- is secret.
CREATE TABLE environments (
    id UUID PRIMARY KEY,
    organization_id UUID REFERENCES organizations(id),
    user_id UUID REFERENCES users(id),
    project_id UUID REFERENCES projects(id),
    repository_id UUID REFERENCES repositories(id),
    name TEXT NOT NULL
        CONSTRAINT environments_name_check CHECK (name ~ '^[a-z][a-z0-9-]{0,62}$'),
    description TEXT NOT NULL DEFAULT '',
    -- What agents may do with the variables and secrets: `none` keeps them
    -- off every runner (the default, so a mirrored `production` never leaks).
    agent_variables TEXT NOT NULL DEFAULT 'none'
        CONSTRAINT environments_agent_variables_check
        CHECK (agent_variables IN ('none', 'read', 'read_write')),
    agent_secrets TEXT NOT NULL DEFAULT 'none'
        CONSTRAINT environments_agent_secrets_check
        CHECK (agent_secrets IN ('none', 'read', 'write', 'read_write')),
    -- Secrets go only to runner hosts an operator enrolled and trusted.
    require_trusted_host BOOLEAN NOT NULL DEFAULT TRUE,
    revision BIGINT NOT NULL DEFAULT 1
        CONSTRAINT environments_revision_check CHECK (revision > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT environments_exactly_one_scope_check
        CHECK (num_nonnulls(organization_id, user_id, project_id, repository_id) = 1)
);

CREATE UNIQUE INDEX environments_organization_name_idx
    ON environments (organization_id, name) WHERE organization_id IS NOT NULL;
CREATE UNIQUE INDEX environments_user_name_idx
    ON environments (user_id, name) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX environments_project_name_idx
    ON environments (project_id, name) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX environments_repository_name_idx
    ON environments (repository_id, name) WHERE repository_id IS NOT NULL;

CREATE TRIGGER record_change AFTER INSERT OR UPDATE OR DELETE ON environments
    FOR EACH ROW EXECUTE FUNCTION record_change(
        'id', 'id,organization_id,user_id,project_id,repository_id');

-- The environment a repository's tasks run with unless the task names one,
-- and the one a task chose. Neither is secret.
ALTER TABLE repositories ADD COLUMN agent_environment TEXT
    CONSTRAINT repositories_agent_environment_check
    CHECK (agent_environment IS NULL OR agent_environment ~ '^[a-z][a-z0-9-]{0,62}$');
ALTER TABLE tasks ADD COLUMN environment TEXT
    CONSTRAINT tasks_environment_check
    CHECK (environment IS NULL OR environment ~ '^[a-z][a-z0-9-]{0,62}$');
